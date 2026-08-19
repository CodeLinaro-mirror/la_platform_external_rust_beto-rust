// Copyright 2026 Google LLC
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

use async_trait::async_trait;
use log::{error, info};
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

use crate::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};

use windows::core::GUID;
use windows::Devices::Enumeration::{DeviceInformation, DevicePairingKinds};
use windows::Devices::WiFiDirect::{
    WiFiDirectAdvertisementPublisher, WiFiDirectAdvertisementPublisherStatus,
    WiFiDirectConnectionListener, WiFiDirectDevice, WiFiDirectDeviceSelectorType,
};
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::{HostName, HostNameType};
use windows::Security::Credentials::PasswordCredential;

/// IANA interface type for IEEE 802.11 wireless network interfaces.
const IF_TYPE_IEEE80211: u32 = 71;

/// Windows-specific implementation of the `WifiDirectMedium` trait using `windows-rs`.
#[derive(Debug, Default)]
pub struct WindowsWifiDirectMedium {
    publisher: Option<WiFiDirectAdvertisementPublisher>,
    listener: Option<WiFiDirectConnectionListener>,
    active_connections: Vec<WiFiDirectDevice>,
    publisher_status_token: Option<i64>,
    listener_token: Option<i64>,
}

impl WindowsWifiDirectMedium {
    /// Creates a new instance of `WindowsWifiDirectMedium`.
    pub fn new() -> Self {
        Self::default()
    }

    async fn connect_to_group_impl(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        info!("Strict Wi-Fi Direct: Initiating P2P connection to group SSID: {}", group.ssid);

        // 1. Get the P2P device selector (specifically for Association Endpoint to find unpaired devices)
        let selector =
            WiFiDirectDevice::GetDeviceSelector2(WiFiDirectDeviceSelectorType::AssociationEndpoint)
                .map_err(|e| {
                    error!("Failed to get Wi-Fi Direct device selector: {e:?}");
                    WifiDirectError::NotAvailable
                })?;

        // 2. Discover nearby devices
        let discover_op = DeviceInformation::FindAllAsyncAqsFilter(&selector).map_err(|e| {
            error!("Failed to start device discovery: {e:?}");
            WifiDirectError::NotAvailable
        })?;

        let devices = tokio::select! {
            res = discover_op => res.map_err(|e| {
                error!("Device discovery failed: {e:?}");
                WifiDirectError::OperationFailed
            })?,
            _ = cancellation_token.cancelled() => {
                info!("Connection cancelled during device discovery");
                return Err(WifiDirectError::OperationCancelled);
            }
        };

        // 3. Match the target device by name (SSID or target_device_name)
        let target_name = if group.ssid.is_empty() {
            group.target_device_name.as_deref().unwrap_or("")
        } else {
            &group.ssid
        };

        let mut target_device_info = None;
        for i in 0..devices.Size().unwrap_or(0) {
            if let Ok(device) = devices.GetAt(i) {
                if let Ok(name) = device.Name() {
                    info!("Discovered P2P device: {name}");
                    if name == target_name {
                        target_device_info = Some(device);
                        break;
                    }
                }
            }
        }

        let device_info = target_device_info.ok_or_else(|| {
            error!("Target Wi-Fi Direct device with name '{target_name}' not found");
            WifiDirectError::NotAvailable
        })?;

        // 4. Pair programmatically if not already paired
        let pairing = device_info.Pairing().map_err(|e| {
            error!("Failed to get device pairing properties: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        if !pairing.IsPaired().unwrap_or(false) {
            info!("Device is not paired. Initiating custom pairing...");
            let custom_pairing = pairing.Custom().map_err(|e| {
                error!("Failed to get custom pairing object: {e:?}");
                WifiDirectError::OperationFailed
            })?;

            let (pairing_op, token) = {
                // Register handler for programmatic pairing confirmation
                let handler = TypedEventHandler::new(
                    move |_,
                          args: windows::core::Ref<
                        windows::Devices::Enumeration::DevicePairingRequestedEventArgs,
                    >| {
                        if let Some(args) = args.as_ref() {
                            info!("Handling custom pairing request: {:?}", args.PairingKind());
                            let _ = args.Accept();
                        }
                        Ok(())
                    },
                );

                let token = custom_pairing.PairingRequested(&handler).map_err(|e| {
                    error!("Failed to register pairing event handler: {e:?}");
                    WifiDirectError::OperationFailed
                })?;

                let pairing_op =
                    custom_pairing.PairAsync(DevicePairingKinds::ConfirmOnly).map_err(|e| {
                        error!("PairAsync failed: {e:?}");
                        WifiDirectError::OperationFailed
                    })?;

                (pairing_op, token)
            }; // handler is dropped here

            let pairing_result = tokio::select! {
                res = pairing_op => res.map_err(|e| {
                    error!("PairAsync execution failed: {e:?}");
                    WifiDirectError::OperationFailed
                })?,
                _ = cancellation_token.cancelled() => {
                    info!("Connection cancelled during pairing");
                    let _ = custom_pairing.RemovePairingRequested(token);
                    return Err(WifiDirectError::OperationCancelled);
                }
            };

            let _ = custom_pairing.RemovePairingRequested(token);

            info!("Pairing result status: {:?}", pairing_result.Status());
        } else {
            info!("Device already paired.");
        }

        // 5. Connect to the Wi-Fi Direct device
        info!("Connecting to Wi-Fi Direct device ID: {}", device_info.Id().unwrap_or_default());
        let connect_op = WiFiDirectDevice::FromIdAsync(&device_info.Id().map_err(|e| {
            error!("Failed to get device ID: {e:?}");
            WifiDirectError::OperationFailed
        })?)
        .map_err(|e| {
            error!("Failed to initiate FromIdAsync: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        let wfd_device = tokio::select! {
            res = connect_op => res.map_err(|e| {
                error!("Connection via FromIdAsync failed: {e:?}");
                WifiDirectError::OperationFailed
            })?,
            _ = cancellation_token.cancelled() => {
                info!("Connection cancelled during FromIdAsync");
                return Err(WifiDirectError::OperationCancelled);
            }
        };

        // 6. Retrieve connection endpoints to get IP address
        let endpoints = wfd_device.GetConnectionEndpointPairs().map_err(|e| {
            error!("Failed to get connection endpoint pairs: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        if endpoints.Size().unwrap_or(0) == 0 {
            error!("No connection endpoints found");
            return Err(WifiDirectError::OperationFailed);
        }

        let endpoint = endpoints.GetAt(0).map_err(|_| WifiDirectError::OperationFailed)?;
        let local_ip_hstr = endpoint
            .LocalHostName()
            .map_err(|_| WifiDirectError::OperationFailed)?
            .ToString()
            .map_err(|_| WifiDirectError::OperationFailed)?;
        let local_ip_str = local_ip_hstr.to_string();
        let interface_ip_addr: IpAddr = local_ip_str.parse().map_err(|e| {
            error!("Failed to parse local IP address '{local_ip_str}': {e:?}");
            WifiDirectError::OperationFailed
        })?;

        info!("Successfully connected. Local Interface IP Address: {interface_ip_addr}");

        Ok(WifiDirectClientNetworkInfo {
            interface_name: "WiFiDirect".to_string(),
            interface_ip_addr,
            scope_id: 0,
            group_token: WifiDirectGroupToken(0),
        })
    }

    async fn create_group_impl(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        info!("Creating Wi-Fi Direct Group: SSID: {}", config.ssid);

        // 1. Initialize the Publisher
        let publisher = WiFiDirectAdvertisementPublisher::new().map_err(|e| {
            error!("Failed to instantiate WiFiDirectAdvertisementPublisher: {e:?}");
            WifiDirectError::NotAvailable
        })?;

        let advertisement = publisher.Advertisement().map_err(|e| {
            error!("Failed to get advertisement properties: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        advertisement.SetIsAutonomousGroupOwnerEnabled(true).map_err(|e| {
            error!("Failed to enable autonomous Group Owner mode: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        // Configure Legacy softAP credentials to override SSID & passphrase
        let legacy_settings = advertisement.LegacySettings().map_err(|e| {
            error!("Failed to get LegacySettings: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        legacy_settings.SetIsEnabled(true).map_err(|e| {
            error!("Failed to enable legacy settings: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        let ssid_hstr = windows::core::HSTRING::from(&config.ssid);
        legacy_settings.SetSsid(&ssid_hstr).map_err(|e| {
            error!("Failed to set Legacy SSID: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        let cred = PasswordCredential::new().map_err(|e| {
            error!("Failed to instantiate PasswordCredential: {e:?}");
            WifiDirectError::OperationFailed
        })?;
        let pwd_hstr = windows::core::HSTRING::from(&config.passphrase);
        cred.SetPassword(&pwd_hstr).map_err(|e| {
            error!("Failed to set legacy passphrase: {e:?}");
            WifiDirectError::OperationFailed
        })?;
        legacy_settings.SetPassphrase(&cred).map_err(|e| {
            error!("Failed to apply legacy passphrase: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        // 2. Setup status change tracking
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tx_mutex = std::sync::Mutex::new(Some(tx));

        let status_token = {
            let status_handler = TypedEventHandler::new(
                move |sender: windows::core::Ref<WiFiDirectAdvertisementPublisher>, _args: windows::core::Ref<windows::Devices::WiFiDirect::WiFiDirectAdvertisementPublisherStatusChangedEventArgs>| {
                    if let Some(pub_ref) = sender.as_ref() {
                        if let Ok(status) = pub_ref.Status() {
                            info!("Wi-Fi Direct Publisher status changed: {status:?}");
                            if status == WiFiDirectAdvertisementPublisherStatus::Started {
                                if let Ok(mut guard) = tx_mutex.lock() {
                                    if let Some(tx) = guard.take() {
                                        let _ = tx.send(Ok(()));
                                    }
                                }
                            } else if status == WiFiDirectAdvertisementPublisherStatus::Aborted {
                                if let Ok(mut guard) = tx_mutex.lock() {
                                    if let Some(tx) = guard.take() {
                                        let _ = tx.send(Err(WifiDirectError::OperationFailed));
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                }
            );

            publisher.StatusChanged(&status_handler).map_err(|e| {
                error!("Failed to register publisher status changed handler: {e:?}");
                WifiDirectError::OperationFailed
            })?
        };

        // 3. Start advertising
        publisher.Start().map_err(|e| {
            error!("Failed to start publisher: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        // Wait for started status event with cancellation support
        tokio::select! {
            res = rx => res.map_err(|_| WifiDirectError::OperationCancelled)??,
            _ = cancellation_token.cancelled() => {
                info!("Group creation cancelled while waiting for publisher to start");
                let _ = publisher.Stop();
                let _ = publisher.RemoveStatusChanged(status_token);
                return Err(WifiDirectError::OperationCancelled);
            }
        }

        // 4. Setup Connection Listener to programmatically accept incoming connections
        let listener = WiFiDirectConnectionListener::new().map_err(|e| {
            error!("Failed to instantiate WiFiDirectConnectionListener: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        let connection_handler = TypedEventHandler::new(
            move |_sender: windows::core::Ref<WiFiDirectConnectionListener>,
                  args: windows::core::Ref<
                windows::Devices::WiFiDirect::WiFiDirectConnectionRequestedEventArgs,
            >| {
                if let Some(args_ref) = args.as_ref() {
                    if let Ok(req) = args_ref.GetConnectionRequest() {
                        if let Ok(dev_info) = req.DeviceInformation() {
                            info!(
                                "Incoming Wi-Fi Direct connection requested from client: {:?}",
                                dev_info.Id()
                            );
                        }
                    }
                }
                Ok(())
            },
        );

        let listener_token = listener.ConnectionRequested(&connection_handler).map_err(|e| {
            error!("Failed to register connection requested handler: {e:?}");
            WifiDirectError::OperationFailed
        })?;

        self.publisher = Some(publisher);
        self.listener = Some(listener);
        self.publisher_status_token = Some(status_token);
        self.listener_token = Some(listener_token);

        // 5. Query local owner IP address dynamically by finding the non-internet wireless adapter
        let mut detected_owner_ip = None;

        // Try to identify the active internet adapter to exclude it
        let mut internet_adapter_id = None;
        if let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() {
            if let Ok(adapter) = profile.NetworkAdapter() {
                if let Ok(interface_type) = adapter.IanaInterfaceType() {
                    if interface_type == IF_TYPE_IEEE80211 {
                        // Wireless (IEEE 802.11)
                        internet_adapter_id = adapter.NetworkAdapterId().ok();
                    }
                }
            }
        }

        if let Ok(hostnames) = NetworkInformation::GetHostNames() {
            for hn in hostnames {
                if let Some(ip) = try_get_wfd_ip(&hn, internet_adapter_id) {
                    detected_owner_ip = Some(ip);
                    break;
                }
            }
        }

        let owner_ip_addr = detected_owner_ip.ok_or_else(|| {
            error!("Failed to dynamically detect Wi-Fi Direct GO IP address");
            WifiDirectError::OperationFailed
        })?;

        info!("Wi-Fi Direct Group created successfully. Owner IP: {owner_ip_addr}");

        // WinRT WiFiDirectAdvertisementPublisher manages soft-AP frequency allocation
        // internally and does not expose a getter for runtime operating frequency.
        // We use the configured frequency if provided, or default to 2.4GHz channel 1 (2412 MHz).
        let frequency_mhz = config.channel.unwrap_or(2412);

        Ok(WifiDirectGroupCreateResult {
            ssid: config.ssid,
            passphrase: config.passphrase,
            frequency_mhz,
            owner_ip_addr,
            scope_id: 0,
            group_token: WifiDirectGroupToken(1),
            local_device_name: None,
        })
    }
}

#[async_trait]
impl WifiDirectMedium for WindowsWifiDirectMedium {
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        self.create_group_impl(config, cancellation_token).await
    }

    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        self.connect_to_group_impl(group, cancellation_token).await
    }

    async fn remove_group(
        &mut self,
        _group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError> {
        info!("Tearing down Windows Wi-Fi Direct Group...");
        if let Some(publisher) = self.publisher.take() {
            let _ = publisher.Stop();
            if let Some(token) = self.publisher_status_token.take() {
                let _ = publisher.RemoveStatusChanged(token);
            }
        }
        if let Some(listener) = self.listener.take() {
            if let Some(token) = self.listener_token.take() {
                let _ = listener.RemoveConnectionRequested(token);
            }
        }
        self.active_connections.clear();
        Ok(())
    }
}

// Helper to dynamically extract the Wi-Fi Direct IP address from hostnames.
fn try_get_wfd_ip(hn: &HostName, internet_adapter_id: Option<GUID>) -> Option<IpAddr> {
    if hn.Type().ok()? != HostNameType::Ipv4 {
        return None;
    }
    let ip_str = hn.ToString().ok()?;
    let ip: IpAddr = ip_str.to_string().parse().ok()?;

    if let IpAddr::V4(ipv4) = ip {
        if ipv4.is_loopback() || ipv4.is_link_local() {
            return None;
        }

        let ip_info = hn.IPInformation().ok()?;
        let adapter = ip_info.NetworkAdapter().ok()?;
        if adapter.IanaInterfaceType().ok()? == 71 {
            // Wireless (IEEE 802.11)
            let adapter_id = adapter.NetworkAdapterId().ok()?;
            if Some(adapter_id) != internet_adapter_id {
                return Some(ip);
            }
        }
    }
    None
}

/// Global static OnceLock for Windows implementation of the Wi-Fi Direct medium.
pub static WIFI_DIRECT: std::sync::OnceLock<Arc<AsyncMutex<WindowsWifiDirectMedium>>> =
    std::sync::OnceLock::new();
