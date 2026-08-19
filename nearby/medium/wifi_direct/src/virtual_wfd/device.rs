// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::{VirtualWifiDirectDevice, WifiDirectState};
use crate::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};
use async_trait::async_trait;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::time::{self, Duration};
use tokio_util::sync::CancellationToken;

/// Virtual implementation of `WifiDirectMedium` that interacts with a `WifiDirectEnvironment`.
#[derive(Clone)]
pub struct VirtualWifiDirectMedium {
    id: u64,
    /// The local IP address.
    pub local_ip: Arc<Mutex<Option<IpAddr>>>,
    state_tx: Arc<Mutex<watch::Sender<WifiDirectState>>>,
    state_rx: watch::Receiver<WifiDirectState>,
    /// Number of times create_group was called.
    pub create_group_calls: Arc<AtomicU32>,
    /// Number of times connect_to_group was called.
    pub connect_to_group_calls: Arc<AtomicU32>,
    /// Number of times remove_group was called.
    pub remove_group_calls: Arc<AtomicU32>,
    fail_create_group: Arc<std::sync::atomic::AtomicBool>,
    /// The last config passed to create_group.
    pub last_group_config: Arc<Mutex<Option<WifiDirectGroupConfig>>>,
}

impl std::fmt::Debug for VirtualWifiDirectMedium {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualWifiDirectMedium")
            .field("id", &self.id)
            .field("local_ip", &self.local_ip)
            .finish()
    }
}

impl VirtualWifiDirectMedium {
    /// Creates a new `VirtualWifiDirectMedium` instance.
    pub fn new(id: u64) -> Self {
        let (state_tx, state_rx) = watch::channel(WifiDirectState::None);
        Self {
            id,
            local_ip: Arc::new(Mutex::new(None)),
            state_tx: Arc::new(Mutex::new(state_tx)),
            state_rx,
            create_group_calls: Arc::new(AtomicU32::new(0)),
            connect_to_group_calls: Arc::new(AtomicU32::new(0)),
            remove_group_calls: Arc::new(AtomicU32::new(0)),
            fail_create_group: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            last_group_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Configures whether the next `create_group` call should fail.
    pub fn set_fail_create_group(&self, fail: bool) {
        self.fail_create_group.store(fail, Ordering::SeqCst);
    }
}

impl VirtualWifiDirectDevice for VirtualWifiDirectMedium {
    fn id(&self) -> u64 {
        self.id
    }

    fn local_ip(&self) -> IpAddr {
        self.local_ip
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)))
    }

    fn set_ip(&self, ip: IpAddr) {
        *self.local_ip.lock().unwrap_or_else(|e| e.into_inner()) = Some(ip);
    }

    fn set_state(&self, state: WifiDirectState) {
        let tx = self.state_tx.lock().unwrap_or_else(|e| e.into_inner());
        let _ = tx.send(state);
    }

    fn state(&self) -> watch::Receiver<WifiDirectState> {
        self.state_rx.clone()
    }
}

#[async_trait]
impl WifiDirectMedium for VirtualWifiDirectMedium {
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        let _ = self.create_group_calls.fetch_add(1, Ordering::SeqCst);
        {
            let mut last_config = self.last_group_config.lock().unwrap_or_else(|e| e.into_inner());
            *last_config = Some(config.clone());
        }
        if self.fail_create_group.load(Ordering::SeqCst) {
            return Err(WifiDirectError::OperationFailed);
        }

        // 1. Transition state to AttemptingGroupOwner
        {
            let tx = self.state_tx.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tx.send(WifiDirectState::AttemptingGroupOwner {
                ssid: config.ssid.clone(),
                passphrase: config.passphrase.clone(),
            });
        }

        // 2. Wait until environment updates state to GroupOwner
        let mut state_rx = self.state_rx.clone();
        let wait_for_go = async {
            loop {
                if let WifiDirectState::GroupOwner { ssid, passphrase, owner_ip, frequency_mhz } =
                    state_rx.borrow().clone()
                {
                    return Ok(WifiDirectGroupCreateResult {
                        ssid,
                        passphrase,
                        owner_ip_addr: owner_ip,
                        frequency_mhz,
                        group_token: WifiDirectGroupToken(1),
                        scope_id: crate::VIRTUAL_WFD_SCOPE_ID,
                        local_device_name: None,
                    });
                }
                tokio::select! {
                    _ = cancellation_token.cancelled() => {
                        return Err(WifiDirectError::OperationFailed);
                    }
                    res = state_rx.changed() => {
                        if res.is_err() {
                            return Err(WifiDirectError::OperationFailed);
                        }
                    }
                }
            }
        };

        time::timeout(Duration::from_secs(5), wait_for_go)
            .await
            .map_err(|_| WifiDirectError::OperationFailed)?
    }

    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        let _ = self.connect_to_group_calls.fetch_add(1, Ordering::SeqCst);

        // 1. Transition state to AttemptingGroupClient
        {
            let tx = self.state_tx.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tx.send(WifiDirectState::AttemptingGroupClient { ssid: group.ssid.clone() });
        }

        // 2. Wait until environment updates state to GroupClient
        let mut state_rx = self.state_rx.clone();
        let wait_for_gc = async {
            loop {
                if let WifiDirectState::GroupClient { .. } = state_rx.borrow().clone() {
                    return Ok(WifiDirectClientNetworkInfo {
                        interface_name: "p2p0".to_string(),
                        interface_ip_addr: self.local_ip(), // Return local routeable IP for mock socket binding
                        group_token: WifiDirectGroupToken(1),
                        scope_id: crate::VIRTUAL_WFD_SCOPE_ID,
                    });
                }
                tokio::select! {
                    _ = cancellation_token.cancelled() => {
                        return Err(WifiDirectError::OperationFailed);
                    }
                    res = state_rx.changed() => {
                        if res.is_err() {
                            return Err(WifiDirectError::OperationFailed);
                        }
                    }
                }
            }
        };

        time::timeout(Duration::from_secs(5), wait_for_gc)
            .await
            .map_err(|_| WifiDirectError::OperationFailed)?
    }

    async fn remove_group(&mut self, _token: WifiDirectGroupToken) -> Result<(), WifiDirectError> {
        let _ = self.remove_group_calls.fetch_add(1, Ordering::SeqCst);
        // Clear state
        {
            let tx = self.state_tx.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tx.send(WifiDirectState::None);
        }
        Ok(())
    }
}
