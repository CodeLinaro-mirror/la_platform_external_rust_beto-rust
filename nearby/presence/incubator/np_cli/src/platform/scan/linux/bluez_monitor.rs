// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Types for working with BlueZ's `AdvertisementMonitor1` and
//! `org.bluez.AdvertisementMonitorManager1` dbus interfaces to scan for BLE advertisements.

use anyhow::anyhow;
use dbus::{
    arg::{self, RefArg as _},
    channel::Sender as _,
    message::SignalArgs as _,
    nonblock::{
        self,
        stdintf::org_freedesktop_dbus::{self, ObjectManager as _, Properties as _},
    },
};
use itertools::Itertools as _;
use log::{debug, warn};
use std::pin::Pin;
use std::{collections, fmt, future, sync};

use crate::platform::scan::linux::DBUS_TIMEOUT;

const DBUS_BLUEZ_SVC: &str = "org.bluez";
// as of bluez 5.64, requires experimental mode
const DBUS_BLUEZ_ADV_MON_MGR_IFACE: &str = "org.bluez.AdvertisementMonitorManager1";
const DBUS_BLUEZ_ADV_MON_IFACE: &str = "org.bluez.AdvertisementMonitor1";
const DBUS_BLUEZ_ADAPTER_IFACE: &str = "org.bluez.Adapter1";
const DBUS_OBJ_MAN_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

/// Find adapters that
pub(crate) async fn adv_mon_mgr_adapters(
    conn: sync::Arc<nonblock::SyncConnection>,
) -> Result<Vec<(bluer::Adapter, dbus::Path<'static>)>, anyhow::Error> {
    let bluez_proxy = nonblock::Proxy::new(DBUS_BLUEZ_SVC, "/", DBUS_TIMEOUT, conn.clone());
    let managed_objects = bluez_proxy.get_managed_objects().await?;

    // bluer doesn't expose this level of detail, so we find the adapter with plain dbus
    let tuples = managed_objects
        .iter()
        .filter(|(_path, props)| {
            props.contains_key(DBUS_BLUEZ_ADV_MON_MGR_IFACE) && props.contains_key(DBUS_PROPS_IFACE)
        })
        .collect::<Vec<_>>();

    let mut new_tuples = vec![];
    for (adapter_path, adapter_props) in tuples {
        debug!("Found matching adapter {adapter_path}",);
        let adapter_address = adapter_props
            .get(DBUS_BLUEZ_ADAPTER_IFACE)
            .and_then(|props| props.get("Address"))
            .and_then(|var| var.as_str())
            .ok_or_else(|| anyhow!("Could not get adapter address"))
            // parse "AA:BB:CC:DD:EE:FF" address
            .and_then(parse_address)?;
        let bluer_session = bluer::Session::new().await?;

        let adapter_proxy =
            nonblock::Proxy::new(DBUS_BLUEZ_SVC, adapter_path, DBUS_TIMEOUT, conn.clone());
        let monitor_types: Vec<String> =
            adapter_proxy.get(DBUS_BLUEZ_ADV_MON_MGR_IFACE, "SupportedMonitorTypes").await?;

        debug!("Supported monitor types: {monitor_types:?}");
        if !monitor_types.iter().any(|t| t == MONITOR_TYPE_OR_PATTERNS) {
            continue;
        }

        let mut bluer_adapter = None;
        for name in bluer_session.adapter_names().await?.iter() {
            let adapter = bluer_session.adapter(name)?;
            if adapter.address().await? == adapter_address {
                bluer_adapter = Some(adapter);
                break;
            }
        }
        let bluer_adapter = match bluer_adapter {
            None => return Err(anyhow!("Could not find adapter for {adapter_address}")),
            Some(a) => a,
        };

        new_tuples.push((bluer_adapter, adapter_path.clone()))
    }

    Ok(new_tuples)
}

/// A BlueZ `org.bluez.AdvertisementMonitor1` RSSI dBm measurement in `[-127, 20]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MonitorRssiDbm {
    value: i16,
}

impl TryFrom<i16> for MonitorRssiDbm {
    type Error = ();

    fn try_from(value: i16) -> Result<Self, Self::Error> {
        if !(-127..=20).contains(&value) {
            return Err(());
        }
        Ok(MonitorRssiDbm { value })
    }
}

/// Defined in BlueZ's `org.bluez.AdvertisementMonitor1` as the value to use for a missing RSSI
const MONITOR_RSSI_THRESHOLD_MISSING: i16 = 127;

/// A BlueZ `org.bluez.AdvertisementMonitor1` RSSI timeout in `[1, 300]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MonitorRssiTimeout {
    seconds: u16,
}

impl TryFrom<u16> for MonitorRssiTimeout {
    type Error = ();

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        if !(1..=300).contains(&value) {
            return Err(());
        }
        Ok(MonitorRssiTimeout { seconds: value })
    }
}

/// Defined in BlueZ's `org.bluez.AdvertisementMonitor1` as the value to use for a missing timeout
const MONITOR_TIMEOUT_MISSING: u16 = 0;

/// A BlueZ `org.bluez.AdvertisementMonitor1` RSSI sampling period multiplier in `[1, 254]`.
///
/// This number is multiplied by 100ms to determine the actual sampling period.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RssiSamplingPeriodMultiplier {
    multiplier: u8,
}

impl TryFrom<u8> for RssiSamplingPeriodMultiplier {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if !(1..=254).contains(&value) {
            return Err(());
        }
        Ok(Self { multiplier: value })
    }
}

/// A BlueZ `org.bluez.AdvertisementMonitor1` RSSI sampling period.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RssiSamplingPeriod {
    /// All advertisement packets from in-range devices would be propagated.
    AllPackets,
    /// Only the first advertisement packet of in-range devices would be propagated. If the device
    /// becomes lost, then the first packet when it is found again will also be propagated.
    #[allow(unused)]
    FirstPacket,
    /// Advertisement packets would be grouped into 100ms * N time period. Packets in the same group
    /// will only be reported once, with the RSSI value being averaged out.
    #[allow(unused)]
    SampledPackets(RssiSamplingPeriodMultiplier),
}

const MONITOR_SAMPLING_PERIOD_MISSING: u16 = 256;

/// The various types of filters BlueZ supports (just one as of 5.46).
#[derive(Clone)]
pub(crate) enum MonitorFilter {
    OrPatterns(Vec<PatternFilter>),
}

const MONITOR_TYPE_OR_PATTERNS: &str = "or_patterns";

impl MonitorFilter {
    /// The type reported as a property in `org.bluez.AdvertisementMonitor1`
    fn bluez_type_code(&self) -> &str {
        match self {
            MonitorFilter::OrPatterns(_) => MONITOR_TYPE_OR_PATTERNS,
        }
    }
}

/// Per <https://github.com/bluez/bluez/blob/master/doc/advertisement-monitor-api.txt>
const PATTERN_MAX_LEN: usize = 31;

/// A BlueZ monitor filter element of the `or_patterns` flavor.
#[derive(Clone)]
pub(crate) struct PatternFilter {
    /// Offset in the AD data, 0-indexed
    start_pos: u8,
    /// AD type.
    /// See <https://btprodspecificationrefs.blob.core.windows.net/assigned-numbers/Assigned%20Number%20Types/Generic%20Access%20Profile.pdf>
    ad_data_type: u8,
    /// Pattern to look for, length <= `PATTERN_MAX_LEN`
    content: Vec<u8>,
}

impl PatternFilter {
    pub(crate) fn from(
        start_pos: u8,
        ad_data_type: u8,
        content: Vec<u8>,
    ) -> Result<PatternFilter, PatternFilterError> {
        if content.len() > PATTERN_MAX_LEN {
            Err(PatternFilterError::ContentTooLong)
        } else {
            Ok(PatternFilter { start_pos, ad_data_type, content })
        }
    }

    /// Create a filter from a 16-bit UUID `uuid` in big-endian byte order (the byte order for UUIDs
    /// as typically denoted).
    pub(crate) fn svc_data_uuid16_complete(uuid: [u8; 2]) -> PatternFilter {
        let mut uuid_pattern = uuid.to_vec();
        // BLE uuids are little-endian
        uuid_pattern.reverse();

        PatternFilter::from(0, AD_DATA_TYPE_SERVICE_DATA_UUID_16_COMPLETE, uuid_pattern)
            .expect("Pattern is not oversize")
    }

    /// Create a filter for the device's local name.
    #[allow(unused)]
    pub(crate) fn local_name_complete(
        name: &str,
        start_pos: u8,
    ) -> Result<PatternFilter, PatternFilterError> {
        PatternFilter::from(start_pos, AD_DATA_TYPE_LOCAL_NAME_COMPLETE, name.as_bytes().to_vec())
    }
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum PatternFilterError {
    /// Content must be <= 31 bytes
    ContentTooLong,
}

impl fmt::Display for PatternFilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatternFilterError::ContentTooLong => {
                write!(f, "PatternFilter error: content must be no more than {PATTERN_MAX_LEN}")
            }
        }
    }
}

// See https://btprodspecificationrefs.blob.core.windows.net/assigned-numbers/Assigned%20Number%20Types/Generic%20Access%20Profile.pdf
const AD_DATA_TYPE_LOCAL_NAME_COMPLETE: u8 = 0x09;
const AD_DATA_TYPE_SERVICE_DATA_UUID_16_COMPLETE: u8 = 0x16;

type DeviceCallback = Pin<Box<dyn future::Future<Output = ()> + Send>>;
type DeviceCallbackMaker = Box<dyn FnMut(bluer::Device) -> DeviceCallback + Send + Sync>;
/// Holds generic conditions that apply for all types of `MonitorFilter`.
pub(crate) struct Monitor {
    filter: MonitorFilter,
    rssi_lo_threshold: Option<MonitorRssiDbm>,
    rssi_hi_threshold: Option<MonitorRssiDbm>,
    rssi_lo_timeout: Option<MonitorRssiTimeout>,
    rssi_hi_timeout: Option<MonitorRssiTimeout>,
    rssi_sampling_period: Option<RssiSamplingPeriod>,
    on_device_found: DeviceCallbackMaker,
    on_device_lost: DeviceCallbackMaker,
}

impl Monitor {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        filter: MonitorFilter,
        rssi_lo_threshold: Option<MonitorRssiDbm>,
        rssi_hi_threshold: Option<MonitorRssiDbm>,
        rssi_lo_timeout: Option<MonitorRssiTimeout>,
        rssi_hi_timeout: Option<MonitorRssiTimeout>,
        rssi_sampling_period: Option<RssiSamplingPeriod>,
        on_device_found: DeviceCallbackMaker,
        on_device_lost: DeviceCallbackMaker,
    ) -> Monitor {
        Monitor {
            filter,
            rssi_lo_threshold,
            rssi_hi_threshold,
            rssi_lo_timeout,
            rssi_hi_timeout,
            rssi_sampling_period,
            on_device_lost,
            on_device_found,
        }
    }
    /// DBus properties for use in `ObjectManager`: `<interface name, <property name, property value>>`
    fn dbus_properties(&self) -> collections::HashMap<String, arg::PropMap> {
        let mut interfaces = collections::HashMap::new();
        let mut props = arg::PropMap::new();
        props.insert("Type".to_owned(), arg::Variant(Box::new(self.bluez_prop_type())));
        props.insert(
            "RSSILowThreshold".to_owned(),
            arg::Variant(Box::new(self.bluez_prop_rssi_lo_threshold())),
        );
        props.insert(
            "RSSIHighThreshold".to_owned(),
            arg::Variant(Box::new(self.bluez_prop_rssi_hi_threshold())),
        );
        props.insert(
            "RSSILowTimeout".to_owned(),
            arg::Variant(Box::new(self.bluez_prop_rssi_lo_timeout())),
        );
        props.insert(
            "RSSIHighTimeout".to_owned(),
            arg::Variant(Box::new(self.bluez_prop_rssi_hi_timeout())),
        );
        props.insert(
            "RSSISamplingPeriod".to_owned(),
            arg::Variant(Box::new(self.bluez_prop_rssi_sampling_period())),
        );
        if let Some(patterns) = self.bluez_prop_patterns() {
            props.insert("Patterns".to_owned(), arg::Variant(Box::new(patterns)));
        }

        interfaces.insert(DBUS_BLUEZ_ADV_MON_IFACE.to_owned(), props);
        interfaces
    }

    fn bluez_prop_type(&self) -> String {
        self.filter.bluez_type_code().to_owned()
    }

    fn bluez_prop_rssi_lo_threshold(&self) -> i16 {
        self.rssi_lo_threshold.map(|r| r.value).unwrap_or(MONITOR_RSSI_THRESHOLD_MISSING)
    }

    fn bluez_prop_rssi_hi_threshold(&self) -> i16 {
        self.rssi_hi_threshold.map(|r| r.value).unwrap_or(MONITOR_RSSI_THRESHOLD_MISSING)
    }

    fn bluez_prop_rssi_lo_timeout(&self) -> u16 {
        self.rssi_lo_timeout.map(|t| t.seconds).unwrap_or(MONITOR_TIMEOUT_MISSING)
    }

    fn bluez_prop_rssi_hi_timeout(&self) -> u16 {
        self.rssi_hi_timeout.map(|t| t.seconds).unwrap_or(MONITOR_TIMEOUT_MISSING)
    }

    fn bluez_prop_rssi_sampling_period(&self) -> u16 {
        self.rssi_sampling_period
            .map(|t| match t {
                RssiSamplingPeriod::AllPackets => 0_u16,
                RssiSamplingPeriod::FirstPacket => 255_u16,
                RssiSamplingPeriod::SampledPackets(m) => m.multiplier as u16,
            })
            .unwrap_or(MONITOR_SAMPLING_PERIOD_MISSING)
    }

    fn bluez_prop_patterns(&self) -> Option<Vec<(u8, u8, Vec<u8>)>> {
        match &self.filter {
            MonitorFilter::OrPatterns(filters) => Some(
                filters
                    .iter()
                    .map(|f| (f.start_pos, f.ad_data_type, f.content.clone()))
                    .collect::<Vec<_>>(),
            ),
        }
    }
}

pub(crate) struct MonitorManager {
    monitor_props: collections::HashMap<dbus::Path<'static>, sync::Arc<sync::Mutex<Monitor>>>,
    next_id: u32,
    mgr_path: dbus::Path<'static>,
}

impl MonitorManager {
    fn new(mgr_path: dbus::Path<'static>) -> MonitorManager {
        MonitorManager { monitor_props: collections::HashMap::new(), next_id: 0, mgr_path }
    }

    /// There is generally only a need to register one manager.
    pub(crate) async fn register(
        monitor_manager_path: dbus::Path<'static>,
        conn: sync::Arc<nonblock::SyncConnection>,
        crossroads: sync::Arc<sync::Mutex<dbus_crossroads::Crossroads>>,
        adapter_path: dbus::Path<'static>,
    ) -> Result<sync::Arc<sync::Mutex<MonitorManager>>, dbus::Error> {
        let monitor_manager =
            sync::Arc::new(sync::Mutex::new(MonitorManager::new(monitor_manager_path.clone())));

        {
            // scope to release the crossroads lock before we try to call RegisterMonitor, which
            // would cause bluez to call GetManagedObjects, and thus deadlock
            let mut cr = crossroads.lock().unwrap();
            // Build an dbus object to hold monitors that implements ObjectManager.
            // Once registered, the child objects will be treated as individual monitors.
            let app_iface_token = cr.register(DBUS_OBJ_MAN_IFACE, |b| {
                // define standard OM signals
                b.signal::<(dbus::Path<'static>, collections::HashMap<String, arg::PropMap>), _>(
                    org_freedesktop_dbus::ObjectManagerInterfacesAdded::NAME,
                    ("object", "interfaces"),
                );
                b.signal::<(dbus::Path<'static>, Vec<String>), _>(
                    org_freedesktop_dbus::ObjectManagerInterfacesRemoved::NAME,
                    ("object", "interfaces"),
                );

                b.method(
                    "GetManagedObjects",
                    (),
                    ("objects",),
                    move |_ctx: &mut dbus_crossroads::Context,
                          mgr: &mut sync::Arc<sync::Mutex<MonitorManager>>,
                          _: ()| {
                        debug!("GetManagedObjects called");
                        Ok((mgr.lock().unwrap().dbus_all_monitor_properties(),))
                    },
                );
            });

            cr.insert(monitor_manager_path.clone(), &[app_iface_token], monitor_manager.clone());
        }
        // Can add monitors before publishing the manager; will be picked up with an initial
        // GetManagedObjects call to the manager. However, since we don't expose the monitor in
        // an unregistered state, that doesn't happen in practice.

        // RegisterMonitor is an async method:
        // https://patches.linaro.org/project/linux-bluetooth/patch/20200916212926.BlueZ.v1.7.Ic8dbe9115e82704b4c0c860eee27ad897db13237@changeid/
        // In practice, this means that other dbus calls (like Activate on a child monitor) are called
        // before this method call gets its (empty) reply.
        // With the blocking dbus API, this required manually rafting a Message to send rather than
        // using the method_call helper, since that expected the next incoming message to be the reply.
        // Fortunately it works just fine as a method call with async io.

        let adapter_proxy =
            nonblock::Proxy::new(DBUS_BLUEZ_SVC, adapter_path, DBUS_TIMEOUT, conn.clone());

        adapter_proxy
            .method_call(DBUS_BLUEZ_ADV_MON_MGR_IFACE, "RegisterMonitor", (monitor_manager_path,))
            .await
            .map(|_: ()| monitor_manager)
    }

    pub(crate) fn add_monitor(
        &mut self,
        monitor: Monitor,
        dbus_conn: sync::Arc<nonblock::SyncConnection>,
        dbus_crossroads: sync::Arc<sync::Mutex<dbus_crossroads::Crossroads>>,
        bluer_adapter: sync::Arc<bluer::Adapter>,
    ) -> Result<dbus::Path<'static>, AddMonitorError> {
        let id = self.next_id;
        self.next_id += 1;
        let monitor_path = dbus::Path::new(format!("{}/monitor{}", self.mgr_path, id)).unwrap();
        debug!("Adding monitor at path {}", &monitor_path);

        let monitor = sync::Arc::new(sync::Mutex::new(monitor));

        // build a monitor
        {
            let mut cr = dbus_crossroads.lock().unwrap();
            let monitor_iface_token = cr.register(DBUS_BLUEZ_ADV_MON_IFACE, |b| {
                let path = monitor_path.clone();
                b.method(
                    "Release",
                    (),
                    (),
                    move |_ctx: &mut dbus_crossroads::Context,
                          _: &mut sync::Arc<sync::Mutex<Monitor>>,
                          _: ()| {
                        debug!("Release called: {path}");
                        Ok(())
                    },
                );
                let path = monitor_path.clone();
                b.method(
                    "Activate",
                    (),
                    (),
                    move |_ctx: &mut dbus_crossroads::Context,
                          _: &mut sync::Arc<sync::Mutex<Monitor>>,
                          _: ()| {
                        debug!("Activate called: {path}");
                        Ok(())
                    },
                );
                let path = monitor_path.clone();
                let adapter = bluer_adapter.clone();
                b.method(
                    "DeviceFound",
                    ("object",),
                    (),
                    move |_ctx: &mut dbus_crossroads::Context,
                          monitor: &mut sync::Arc<sync::Mutex<Monitor>>,
                          (object,): (dbus::Path,)| {
                        debug!("DeviceFound called: {path} {object}");
                        match device_for_path(object, &adapter) {
                            Ok(d) => {
                                tokio::spawn((monitor.lock().unwrap().on_device_found)(d));
                            }
                            Err(e) => warn!("Device lookup failed: {e:?}"),
                        };
                        Ok(())
                    },
                );
                let path = monitor_path.clone();
                let adapter = bluer_adapter.clone();
                b.method(
                    "DeviceLost",
                    ("object",),
                    (),
                    move |_ctx: &mut dbus_crossroads::Context,
                          monitor: &mut sync::Arc<sync::Mutex<Monitor>>,
                          (object,): (dbus::Path,)| {
                        debug!("DeviceLost called: {path} {object}");

                        match device_for_path(object, &adapter) {
                            Ok(d) => {
                                tokio::spawn((monitor.lock().unwrap().on_device_lost)(d));
                            }
                            Err(e) => warn!("Could not get device: {e:?}"),
                        }
                        Ok(())
                    },
                );

                b.property("Type")
                    .get(|_prop_ctx, monitor| Ok(monitor.lock().unwrap().bluez_prop_type()));
                b.property("RSSILowThreshold").get(|_prop_ctx, monitor| {
                    Ok(monitor.lock().unwrap().bluez_prop_rssi_lo_threshold())
                });
                b.property("RSSIHighThreshold").get(|_prop_ctx, monitor| {
                    Ok(monitor.lock().unwrap().bluez_prop_rssi_hi_threshold())
                });
                b.property("RSSILowTimeout").get(|_prop_ctx, monitor| {
                    Ok(monitor.lock().unwrap().bluez_prop_rssi_lo_timeout())
                });
                b.property("RSSIHighTimeout").get(|_prop_ctx, monitor| {
                    Ok(monitor.lock().unwrap().bluez_prop_rssi_hi_timeout())
                });
                b.property("RSSISamplingPeriod").get(|_prop_ctx, monitor| {
                    Ok(monitor.lock().unwrap().bluez_prop_rssi_sampling_period())
                });
                if let Some(patterns) = monitor.lock().unwrap().bluez_prop_patterns() {
                    b.property("Patterns").get(move |_prop_ctx, _monitor| Ok(patterns.clone()));
                };
            });

            // TODO why does the path show up twice in d-feet? Crossroads bug or d-feet bug?
            cr.insert(monitor_path.clone(), &[monitor_iface_token], monitor.clone());
        }

        // send a signal now that there's a new monitor
        dbus_conn
            .send(
                org_freedesktop_dbus::ObjectManagerInterfacesAdded {
                    object: monitor_path.clone(),
                    interfaces: monitor.lock().unwrap().dbus_properties(),
                }
                .to_emit_message(&self.mgr_path),
            )
            .map_err(|_| AddMonitorError)?;

        self.monitor_props.insert(monitor_path.clone(), monitor);
        Ok(monitor_path)
    }

    /// Get DBus flavored properties for all monitors for use in ObjectManager
    fn dbus_all_monitor_properties(
        &self,
    ) -> collections::HashMap<dbus::Path<'static>, collections::HashMap<String, arg::PropMap>> {
        let map = self
            .monitor_props
            .iter()
            .map(|(path, monitor)| (path.clone(), monitor.lock().unwrap().dbus_properties()))
            .collect();

        map
    }
}

#[derive(thiserror::Error, Debug)]
pub(crate) struct AddMonitorError;

impl fmt::Display for AddMonitorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddMonitorError")
    }
}

fn device_for_path(
    path: dbus::Path,
    adapter: &bluer::Adapter,
) -> Result<bluer::Device, anyhow::Error> {
    // device path is something like /org/bluez/hci0/dev_04_21_44_C1_4C_CD
    path.split('/')
        .next_back()
        .ok_or_else(|| anyhow!("Invalid device path - not / separated: {path}"))
        .map(|path_suffix| path_suffix.split('_').skip(1).join(":"))
        .and_then(|s| parse_address(&s))
        .and_then(|addr| adapter.device(addr).map_err(|e| e.into()))
}

/// Parse :-delimited hex bluetooth addresses
pub(crate) fn parse_address(s: &str) -> Result<bluer::Address, anyhow::Error> {
    s.split(':')
        .map(hex::decode)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.into())
        .and_then(|chunks| {
            if chunks.is_empty() {
                Err(anyhow!("Address not :-separated: {s}"))
            } else {
                chunks
                    .into_iter()
                    .map(|chunk| {
                        chunk.first().ok_or_else(|| anyhow!("Invalid chunk: {s}")).copied()
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .and_then(|vec| {
                        vec.try_into().map_err(|_e| anyhow!("Address did not have 6 bytes: {s}"))
                    })
            }
        })
        .map(bluer::Address::new)
}
