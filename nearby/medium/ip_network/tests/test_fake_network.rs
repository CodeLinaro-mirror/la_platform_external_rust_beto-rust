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

#![allow(clippy::unwrap_used)]
//! Tests for fake IP Network implementations.

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use ip_network::api::{
        BluetoothL2capClientOptions, BluetoothL2capServerOptions, BluetoothOptions, NetworkApi,
        NetworkCapabilities, NetworkError, NetworkHandle, NetworkInfo, NetworkLibError,
        NetworkRequest, NetworkState, NetworkTransport,
    };
    use tokio::sync::watch;

    const FAKE_SERVER_PSM: u16 = 42;

    #[derive(Clone, Default)]
    struct FakeNetworkApi;

    #[async_trait]
    impl NetworkApi for FakeNetworkApi {
        fn get() -> Result<Self, NetworkLibError>
        where
            Self: Sized,
        {
            Ok(FakeNetworkApi)
        }

        async fn request_network(
            &self,
            request: NetworkRequest,
        ) -> Result<Box<dyn NetworkHandle>, NetworkError> {
            match request.transport {
                NetworkTransport::Bluetooth { ref options } => match options {
                    BluetoothOptions::L2capServer(_server_options) => {
                        // Simulate successful server request
                        let handle = FakeNetworkHandle::new(Some(NetworkCapabilities {
                            psm: FAKE_SERVER_PSM,
                        }));
                        Ok(Box::new(handle))
                    }
                    BluetoothOptions::L2capClient(client_options) => {
                        if client_options.psm == FAKE_SERVER_PSM {
                            // Simulate successful client request to the fake server PSM
                            let handle = FakeNetworkHandle::new(None);
                            Ok(Box::new(handle))
                        } else {
                            Err(NetworkError::InvalidRequest("Unsupported options".to_string()))
                        }
                    }
                }, // Catch any other transport types
                   // _ => Err(NetworkError::InvalidRequest("Unsupported transport".to_string())),
            }
        }
    }

    #[derive(Debug)]
    struct FakeNetworkHandle {
        capabilities: Option<NetworkCapabilities>,
        state_tx: watch::Sender<NetworkState>,
        state_rx: watch::Receiver<NetworkState>,
    }

    impl FakeNetworkHandle {
        fn new(capabilities: Option<NetworkCapabilities>) -> Self {
            let (state_tx, state_rx) = watch::channel(NetworkState::Unavailable);
            FakeNetworkHandle { capabilities, state_tx, state_rx }
        }

        fn set_state(&self, new_state: NetworkState) {
            self.state_tx.send(new_state).unwrap();
        }
    }

    #[async_trait]
    impl NetworkHandle for FakeNetworkHandle {
        fn state(&mut self) -> Result<watch::Receiver<NetworkState>, NetworkError> {
            Ok(self.state_rx.clone())
        }

        fn get_capabilities(&self) -> Option<NetworkCapabilities> {
            self.capabilities.clone()
        }

        fn get_network_info(&self) -> Option<NetworkInfo> {
            if *self.state_rx.borrow() == NetworkState::Unavailable {
                None
            } else {
                Some(NetworkInfo {
                    handle: 12345,
                    interface_name: "fake0".to_string(),
                    addresses: vec!["192.168.1.1".to_string(), "fe80::1".to_string()],
                })
            }
        }

        fn bind_socket(&self, _fd: i32) -> Result<(), NetworkError> {
            Ok(())
        }

        async fn stop(self: Box<Self>) -> Result<(), NetworkError> {
            self.set_state(NetworkState::Unavailable);
            Ok(())
        }
    }

    #[test]
    fn test_fake_server_request_success() {
        let api = FakeNetworkApi::get().unwrap();
        let request = NetworkRequest {
            transport: NetworkTransport::Bluetooth {
                options: BluetoothOptions::L2capServer(BluetoothL2capServerOptions {
                    header_compression: true,
                }),
            },
        };
        let handle_result = futures::executor::block_on(api.request_network(request));
        assert!(handle_result.is_ok());
        let mut handle = handle_result.unwrap();
        assert_eq!(handle.get_capabilities(), Some(NetworkCapabilities { psm: FAKE_SERVER_PSM }));
        assert!(matches!(*handle.state().unwrap().borrow(), NetworkState::Unavailable));
    }

    #[test]
    fn test_fake_client_request_success() {
        let api = FakeNetworkApi::get().unwrap();
        let request = NetworkRequest {
            transport: NetworkTransport::Bluetooth {
                options: BluetoothOptions::L2capClient(BluetoothL2capClientOptions {
                    psm: FAKE_SERVER_PSM,
                    remote_address: "00:11:22:33:44:55".to_string(),
                    header_compression: true,
                }),
            },
        };
        let handle_result = futures::executor::block_on(api.request_network(request));
        assert!(handle_result.is_ok());
        let handle = handle_result.unwrap();
        assert_eq!(handle.get_capabilities(), None);
    }

    #[test]
    fn test_fake_client_request_fail() {
        let api = FakeNetworkApi::get().unwrap();
        let request = NetworkRequest {
            transport: NetworkTransport::Bluetooth {
                options: BluetoothOptions::L2capClient(BluetoothL2capClientOptions {
                    psm: 999, // Wrong PSM
                    remote_address: "00:11:22:33:44:55".to_string(),
                    header_compression: true,
                }),
            },
        };
        let handle_result = futures::executor::block_on(api.request_network(request));
        assert!(matches!(handle_result, Err(NetworkError::InvalidRequest(_))));
    }

    #[test]
    fn test_fake_handle_state_change() {
        let mut handle = FakeNetworkHandle::new(Some(NetworkCapabilities { psm: FAKE_SERVER_PSM }));
        let state_rx = handle.state().unwrap();

        assert!(matches!(*state_rx.borrow(), NetworkState::Unavailable));
        assert_eq!(handle.get_network_info(), None);

        let fake_info = NetworkInfo {
            handle: 12345,
            interface_name: "fake0".to_string(),
            addresses: vec!["192.168.1.1".to_string(), "fe80::1".to_string()],
        };
        handle.set_state(NetworkState::Available { network: fake_info.clone() });

        assert!(matches!(*state_rx.borrow(), NetworkState::Available { .. }));
        assert_eq!(handle.get_network_info(), Some(fake_info));

        futures::executor::block_on(Box::new(handle).stop()).unwrap();
        assert!(matches!(*state_rx.borrow(), NetworkState::Unavailable));
    }

    #[test]
    fn test_fake_handle_bind_socket() {
        let handle = FakeNetworkHandle::new(None);
        // Simulate network being available
        let fake_info = NetworkInfo {
            handle: 12345,
            interface_name: "fake0".to_string(),
            addresses: vec!["192.168.1.1".to_string(), "fe80::1".to_string()],
        };
        handle.set_state(NetworkState::Available { network: fake_info });

        // Call bind_socket, it should return Ok for the fake
        let bind_result = handle.bind_socket(99); // Use a dummy FD value
        assert!(bind_result.is_ok());
    }
}
