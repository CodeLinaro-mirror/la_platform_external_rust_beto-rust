// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

//! Android platform implementation for the ip_network medium.
/// FFI export needs to be public.
pub mod ffi;

use crate::api::{
    BluetoothOptions, NetworkApi, NetworkCapabilities, NetworkError, NetworkHandle, NetworkInfo,
    NetworkLibError, NetworkRequest, NetworkState, NetworkTransport,
};
use async_trait::async_trait;
use log::{info, warn};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::watch;
use tokio::task::JoinHandle;

static NETWORK: OnceLock<Arc<dyn ffi::NetworkFfi>> = OnceLock::new();

/// Sets up the Network FFI.
///
/// This function is called by the FFI layer to provide the Android implementation of the `NetworkFfi`
/// trait. It should be called before any network operations are performed.
pub fn setup_network(network: Arc<dyn ffi::NetworkFfi>) {
    info!("Initializing IP Network Android dependencies");
    if NETWORK.set(network).is_err() {
        warn!("IP Network Android dependencies already initialized");
    }
}

/// Android implementation of the `NetworkApi`.
pub(crate) struct AndroidNetwork {}

#[async_trait]
impl NetworkApi for AndroidNetwork {
    fn get() -> Result<Self, NetworkLibError>
    where
        Self: Sized,
    {
        Ok(AndroidNetwork {})
    }

    async fn request_network(
        &self,
        request: NetworkRequest,
    ) -> Result<Box<dyn NetworkHandle>, NetworkError> {
        #[allow(clippy::expect_used)]
        let network = NETWORK.get().expect("Android IP Network not initialized");
        let request_ffi: ffi::NetworkRequestFfi = request.try_into()?;
        let event_receiver = network.request_network(request_ffi).map_err(|e| match e {
            ffi::NetworkErrorFfi::InvalidRequest(msg) => NetworkError::InvalidRequest(msg),
            ffi::NetworkErrorFfi::OperationFailed(msg) => NetworkError::OperationFailed(msg),
        })?;
        let handle = NetworkHandleImpl::new(event_receiver)?;
        Ok(Box::new(handle))
    }
}

#[derive(Debug)]
struct NetworkHandleImpl {
    event_receiver: Arc<dyn ffi::NetworkEventReceiverFfi>,
    event_listening_task: JoinHandle<()>,
    network_state_receiver: watch::Receiver<NetworkState>,
    capabilities: Arc<Mutex<Option<NetworkCapabilities>>>,
}

#[async_trait]
impl NetworkHandle for NetworkHandleImpl {
    fn state(&mut self) -> Result<watch::Receiver<NetworkState>, NetworkError> {
        Ok(self.network_state_receiver.clone())
    }

    fn get_capabilities(&self) -> Option<NetworkCapabilities> {
        #[allow(clippy::expect_used)]
        self.capabilities.lock().expect("Lock should not be poisoned").clone()
    }

    fn get_network_info(&self) -> Option<NetworkInfo> {
        match *self.network_state_receiver.borrow() {
            NetworkState::Available { ref network } => Some(network.clone()),
            _ => None,
        }
    }

    fn bind_socket(&self, fd: i32) -> Result<(), NetworkError> {
        self.event_receiver.bind_socket(fd).map_err(|e| match e {
            ffi::NetworkErrorFfi::InvalidRequest(msg) => NetworkError::InvalidRequest(msg),
            ffi::NetworkErrorFfi::OperationFailed(msg) => NetworkError::OperationFailed(msg),
        })
    }

    async fn stop(self: Box<Self>) -> Result<(), NetworkError> {
        self.event_receiver.stop();
        Ok(())
    }
}

impl Drop for NetworkHandleImpl {
    fn drop(&mut self) {
        self.event_receiver.stop();
        self.event_listening_task.abort();
    }
}

impl From<ffi::NetworkCapabilitiesFfi> for NetworkCapabilities {
    fn from(ffi: ffi::NetworkCapabilitiesFfi) -> Self {
        NetworkCapabilities { psm: ffi.psm }
    }
}

impl From<ffi::NetworkInfoFfi> for NetworkInfo {
    fn from(ffi: ffi::NetworkInfoFfi) -> Self {
        NetworkInfo {
            handle: ffi.handle,
            interface_name: ffi.interface_name,
            addresses: ffi.addresses,
        }
    }
}

impl NetworkHandleImpl {
    fn new(event_receiver: Arc<dyn ffi::NetworkEventReceiverFfi>) -> Result<Self, NetworkError> {
        let initial_state_ffi = event_receiver.get_initial_state();

        let initial_state;
        let mut initial_capabilities: Option<NetworkCapabilities> = None;

        match initial_state_ffi {
            ffi::NetworkStateFfi::Waiting { capabilities } => {
                initial_capabilities = Some(capabilities.into());
                initial_state = NetworkState::Waiting;
            }
            ffi::NetworkStateFfi::Available { network } => {
                // Capabilities are not applicable for an already available client connection
                initial_state = NetworkState::Available { network: network.into() };
            }
            ffi::NetworkStateFfi::Unavailable { network } => {
                event_receiver.stop();
                return Err(NetworkError::OperationFailed(format!(
                    "Unexpected initial state: Unavailable, network: {:?}",
                    NetworkInfo::from(network)
                )));
            }
        };

        let (network_state_sender, network_state_receiver) = watch::channel(initial_state);

        let capabilities = Arc::new(Mutex::new(initial_capabilities));

        let event_listening_task = Self::listen_to_network_events(
            event_receiver.clone(),
            network_state_sender,
            capabilities.clone(),
        );

        Ok(Self { event_receiver, event_listening_task, network_state_receiver, capabilities })
    }

    fn listen_to_network_events(
        event_receiver: Arc<dyn ffi::NetworkEventReceiverFfi>,
        network_state_sender: watch::Sender<NetworkState>,
        capabilities_cache: Arc<Mutex<Option<NetworkCapabilities>>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(event) = event_receiver.event().await {
                let network_state = match event {
                    ffi::NetworkEventFfi::OnAvailable { network } => {
                        NetworkState::Available { network: network.into() }
                    }
                    ffi::NetworkEventFfi::OnLost { .. } => NetworkState::Waiting,
                    ffi::NetworkEventFfi::OnUnavailable => {
                        #[allow(clippy::expect_used)]
                        let mut guard =
                            capabilities_cache.lock().expect("Lock should not be poisoned");
                        *guard = None;
                        NetworkState::Unavailable
                    }
                };
                if network_state_sender.send(network_state).is_err() {
                    warn!("Failed to send network state");
                    break;
                }
            }
        })
    }
}

impl TryFrom<NetworkRequest> for ffi::NetworkRequestFfi {
    type Error = NetworkError;

    fn try_from(request: NetworkRequest) -> Result<Self, Self::Error> {
        let transport_ffi = match request.transport {
            NetworkTransport::Bluetooth { options } => match options {
                BluetoothOptions::L2capServer(server_options) => {
                    let bt_options_ffi = ffi::BluetoothL2capServerOptionsFfi {
                        header_compression: server_options.header_compression,
                    };
                    ffi::NetworkTransportFfi::Bluetooth {
                        options: ffi::BluetoothOptionsFfi::L2capServer { options: bt_options_ffi },
                    }
                }
                BluetoothOptions::L2capClient(client_options) => {
                    let bt_options_ffi = ffi::BluetoothL2capClientOptionsFfi {
                        psm: client_options.psm,
                        remote_address: client_options.remote_address,
                        header_compression: client_options.header_compression,
                    };
                    ffi::NetworkTransportFfi::Bluetooth {
                        options: ffi::BluetoothOptionsFfi::L2capClient { options: bt_options_ffi },
                    }
                }
            },
        };

        Ok(ffi::NetworkRequestFfi { transport: transport_ffi })
    }
}
