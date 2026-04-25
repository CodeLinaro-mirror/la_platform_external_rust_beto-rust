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

use crate::{scan::ServiceDataHandler, util};
use anyhow::anyhow;
use dbus::channel::MatchingReceiver as _;
use log::{debug, info, warn};
use std::{
    future,
    iter::Iterator as _,
    sync::{self, Arc},
    time,
};

use self::bluez_monitor::{
    adv_mon_mgr_adapters, Monitor, MonitorFilter, MonitorManager, PatternFilter, RssiSamplingPeriod,
};

mod bluez_monitor;

const DBUS_TIMEOUT: time::Duration = time::Duration::from_millis(5000);

const MONITOR_ROOT_DBUS_PATH: &str = "/com/google/ambient/nearby/bluez/monitors";

// bluer doesn't support BLE adv scanning yet, so see what we can do with plain dbus
pub(crate) async fn bluez_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    // TODO remove bluetooth dbus policy hacks in /etc/dbus-1/system.d/mbp-bluetooth.conf

    // The resource is a task that should be spawned onto a tokio compatible
    // reactor ASAP. If the resource ever finishes, you lost connection to D-Bus.
    //
    // To shut down the connection, both call _handle.abort() and drop the connection.
    let (resource, conn) = dbus_tokio::connection::new_system_sync()?;
    let _handle = tokio::spawn(async {
        let err = resource.await;
        panic!("Lost connection to D-Bus: {err}");
    });

    debug!("Dbus id: {}", conn.unique_name());

    let (bluer_adapter, adapter_path) =
        adv_mon_mgr_adapters(conn.clone()).await?.into_iter().next().ok_or_else(|| {
            anyhow!("No compatible adapters found. Did you follow the setup instructions?",)
        })?;

    let bluer_adapter = sync::Arc::new(bluer_adapter);

    // turn on the adapter
    if !bluer_adapter.is_powered().await? {
        info!("Powering on adapter");
        bluer_adapter.set_powered(true).await?;
    }

    let crossroads = sync::Arc::new(sync::Mutex::new(dbus_crossroads::Crossroads::new()));
    // let crossroads handle method calls (lifted from Crossreads.serve())
    let cr = crossroads.clone();
    let _ = conn.start_receive(
        dbus::message::MatchRule::new_method_call(),
        Box::new(move |msg, conn| {
            cr.lock().unwrap().handle_message(msg, conn).unwrap();
            true
        }),
    );

    let monitor_manager = MonitorManager::register(
        dbus::Path::new(MONITOR_ROOT_DBUS_PATH).unwrap(),
        conn.clone(),
        crossroads.clone(),
        adapter_path,
    )
    .await?;

    let service_data_handler = Arc::new(service_data_handler);
    monitor_manager.lock().unwrap().add_monitor(
        Monitor::new(
            MonitorFilter::OrPatterns(vec![PatternFilter::svc_data_uuid16_complete(
                np_adv::NP_SVC_UUID,
            )]),
            None,
            None,
            None,
            None,
            Some(RssiSamplingPeriod::AllPackets),
            Box::new(move |d: bluer::Device| {
                let service_data_handler_arc_clone = service_data_handler.clone();
                Box::pin(async move {
                    // TODO figure out how to integrate async calls into a result chain
                    info!("Device found: name={:?} {:?}", d.name().await, d);
                    let service_data = d.service_data().await.map_err(|e| e.into());
                    info!("Service data: {service_data:?}");
                    let np_res = service_data
                        .and_then(|maybe_map| {
                            maybe_map.ok_or_else(|| anyhow!("No service data present"))
                        })
                        .and_then(|map| {
                            map.get(&util::uuid::expand_shortest_uuid(&np_adv::NP_SVC_UUID))
                                .cloned()
                                .ok_or_else(|| anyhow!("No NP svc UUID present"))
                        })
                        .map(|bytes: Vec<u8>| {
                            info!("NP data: {:?}", hex::encode_upper(&bytes));
                            service_data_handler_arc_clone.on_np_data("", &bytes);
                        });

                    if np_res.is_err() {
                        warn!("Error processing NP data: {:?}", np_res.unwrap_err());
                    }
                })
            }),
            Box::new(|d| Box::pin(async move { info!("Device lost: {d:?}") })),
        ),
        conn.clone(),
        crossroads.clone(),
        bluer_adapter.clone(),
    )?;

    // TODO discover existing devices at startup / subscribe to changes?

    // Start device discovery since it's needed to make advertisement monitoring see NP advs. Oddly
    // there are other types of advertisements that seemingly do not require this to be visible;
    // a JBL speaker's advertisements were visible without this.
    // Equivalent to bluetoothctl's `scan on`.
    let _events = bluer_adapter.discover_devices().await?;

    // Run forever
    future::pending::<()>().await;

    unreachable!()
}
