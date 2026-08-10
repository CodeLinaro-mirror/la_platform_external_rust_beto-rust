// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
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
//
//

use crate::api::{ServiceId, VisibilityScope};
use crate::discovery::wakeup::WakeupAdv;
use crate::medium::{
    BroadcastMediumRequest, BroadcastPriority, ConnectionServerId, ConnectionServerInfo,
    ConnectionServerType, MediumManager,
};
use crate::service_registration;
use crate::service_registration::wakeup_scan::WakeupScanState;
use crate::service_registration::{BroadcastEngine, ServiceInfo, TemporaryCredentialInfo};
use crate::system_state::{ScreenState, SystemStateProvider};
use async_trait::async_trait;
use identity_codec::api::Codec;
use log::{info, warn};
use rand::Rng;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio::time::sleep;

pub(super) const INSTANT_ON_LOST_PERIOD_MS: u64 = 3000;
const INSTANT_ON_LOST_CHANNEL_SIZE: usize = 40;
const SESSION_ID_ROTATION_INTERVAL_MIN_SECONDS: u64 = 12 * 60;
const SESSION_ID_ROTATION_INTERVAL_MAX_SECONDS: u64 = 15 * 60;

/// Defines the concrete actions the `StateManager` can instruct the `BroadcastEngine` to perform.
#[derive(Eq, PartialEq, Debug)]
#[allow(dead_code)]
pub(crate) enum EngineActionV2 {
    /// Instructs the engine to update broadcast advertisements via the `MediumManager`.
    UpdateBroadcast {
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
        instant_on_lost_seq_num: Option<u64>,
    },
    /// Instructs the engine to update the connection server setup via the `MediumManager`.
    UpdateConnectionServer { server_config: HashMap<ConnectionServerId, ConnectionServerType> },
}

/// Defines the internal state machine for the broadcast engine.
#[cfg_attr(test, mockall::automock)]
#[allow(dead_code)]
pub(crate) trait BroadcastEngineStateManager: Send + Sync {
    /// Sets or updates the set of registered services and active temporary credentials.
    fn update_broadcast_requests(
        &mut self,
        requests: HashMap<VisibilityScope, Vec<ServiceInfo>>,
        temp_credentials: HashMap<ServiceId, TemporaryCredentialInfo>,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Sets or updates the set of wakeup advertisements.
    fn update_wakeup_adv(
        &mut self,
        requests: HashMap<ServiceId, VisibilityScope>,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Called when the wakeup state changes.
    fn on_wake_up_state_changed(
        &mut self,
        state: WakeupScanState,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Called when the screen state changes.
    fn on_screen_state_changed(
        &mut self,
        state: ScreenState,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Called when the connection server information changes.
    fn on_server_info_changed(
        &mut self,
        server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Called when the local identity credentials have changed.
    fn on_local_identity_changed(&mut self)
        -> service_registration::Result<Option<EngineActionV2>>;

    /// Called periodically to rotate the broadcast session ID.
    fn on_rotate_session_id(&mut self) -> service_registration::Result<Option<EngineActionV2>>;

    /// Stops an "instant on-lost" advertisement.
    fn on_stop_instant_on_lost_adv(
        &mut self,
        seq_num: u64,
    ) -> service_registration::Result<Option<EngineActionV2>>;

    /// Broadcasts a 7-byte migration session ID.
    fn broadcast_migration_session_id(
        &mut self,
        session_id: [u8; 7],
    ) -> service_registration::Result<(Option<u16>, Option<EngineActionV2>)>;

    /// Stops a migration session ID broadcast.
    fn stop_migration_session_id_broadcast(
        &mut self,
        session_id: [u8; 7],
    ) -> service_registration::Result<Option<EngineActionV2>>;
}

/// The internal implementation of the `BroadcastEngineV2`.
pub(crate) struct BroadcastEngineV2Impl<SM: BroadcastEngineStateManager> {
    inner: Arc<EngineInnerV2<SM>>,
    /// Handle to the background task that monitors screen state changes.
    screen_event_handle: JoinHandle<()>,
    /// Handle to the background task that listens for local identity credential invalidations.
    broadcast_invalidated_handle: JoinHandle<()>,
    /// Handle to the background task that manages "Instant On-Lost" advertisement timers.
    instant_on_lost_handle: JoinHandle<()>,
    /// Handle to the background task that rotates the broadcast session ID.
    session_id_rotation_handle: JoinHandle<()>,
}

struct EngineInnerV2<SM: BroadcastEngineStateManager> {
    /// Serializes all operations that modify physical mediums.
    medium_lock: AsyncMutex<()>,
    /// The central, synchronous state machine.
    state_manager: Arc<Mutex<SM>>,
    /// Manages all physical communication mediums.
    medium_manager: Arc<dyn MediumManager>,
    /// A channel for initiating "Instant On-Lost" advertisements.
    instant_on_lost_start_sender: mpsc::Sender<u64>,
}

impl<SM: BroadcastEngineStateManager> Drop for BroadcastEngineV2Impl<SM> {
    fn drop(&mut self) {
        self.screen_event_handle.abort();
        self.broadcast_invalidated_handle.abort();
        self.instant_on_lost_handle.abort();
        self.session_id_rotation_handle.abort();
    }
}

#[async_trait]
impl<SM: BroadcastEngineStateManager + 'static> BroadcastEngine for BroadcastEngineV2Impl<SM> {
    async fn set_requests(
        &self,
        request: HashMap<VisibilityScope, Vec<ServiceInfo>>,
        temp_credentials: HashMap<ServiceId, TemporaryCredentialInfo>,
    ) -> service_registration::Result<()> {
        info!("BroadcastEngineV2: set_requests called");
        self.inner
            .with_state_manager_and_execute(|sm| {
                sm.update_broadcast_requests(request, temp_credentials)
            })
            .await
    }

    async fn on_wake_up_state_changed(&self, state: WakeupScanState) {
        info!("BroadcastEngineV2: on_wake_up_state_changed called with state: {state:?}");
        if let Err(e) =
            self.inner.with_state_manager_and_execute(|sm| sm.on_wake_up_state_changed(state)).await
        {
            warn!("Failed to update medium on wake up state change: {e}");
        }
    }

    async fn broadcast_migration_session_id(
        &self,
        session_id: [u8; 7],
        duration: std::time::Duration,
    ) -> service_registration::Result<Option<u16>> {
        info!("BroadcastEngineV2: broadcast_migration_session_id called for duration {duration:?}");
        let (psm, action) = {
            #[allow(clippy::expect_used)]
            let mut sm =
                self.inner.state_manager.lock().expect("Broadcast StateManager lock poisoned");
            sm.broadcast_migration_session_id(session_id)?
        };
        if let Some(action) = action {
            self.inner.execute_action(action).await?;
        }

        let inner_clone = self.inner.clone();
        drop(tokio::spawn(async move {
            tokio::time::sleep(duration).await;
            if let Err(e) = inner_clone
                .with_state_manager_and_execute(|sm| {
                    sm.stop_migration_session_id_broadcast(session_id)
                })
                .await
            {
                warn!("Failed to stop migration session ID broadcast: {e}");
            }
        }));

        Ok(psm)
    }
}

#[async_trait]
impl<SM: BroadcastEngineStateManager + 'static> WakeupAdv for BroadcastEngineV2Impl<SM> {
    async fn set_wakeup_adv(&self, requests: HashMap<ServiceId, VisibilityScope>) {
        info!("BroadcastEngineV2: set_wakeup_adv called");
        if let Err(e) =
            self.inner.with_state_manager_and_execute(|sm| sm.update_wakeup_adv(requests)).await
        {
            warn!("Failed to update wakeup advertisements: {e}");
        }
    }
}

impl<SM: BroadcastEngineStateManager + 'static> BroadcastEngineV2Impl<SM> {
    #[allow(dead_code)]
    pub(crate) fn new(
        state_manager: SM,
        medium_manager: Arc<dyn MediumManager>,
        system_state_provider: Arc<dyn SystemStateProvider>,
        identity_codec: Arc<dyn Codec>,
    ) -> Self {
        let (instant_on_lost_start_sender, instant_on_lost_start_receiver) =
            mpsc::channel(INSTANT_ON_LOST_CHANNEL_SIZE);
        let inner = Arc::new(EngineInnerV2 {
            medium_lock: Default::default(),
            state_manager: Arc::new(Mutex::new(state_manager)),
            medium_manager,
            instant_on_lost_start_sender,
        });

        let screen_event_handle = Self::spawn_screen_state_subscriber(
            system_state_provider.observe_screen_state(),
            inner.clone(),
        );
        let broadcast_invalidated_handle =
            Self::spawn_identity_change_subscriber(identity_codec, inner.clone());
        let instant_on_lost_handle =
            Self::spawn_instant_on_lost_subscriber(instant_on_lost_start_receiver, inner.clone());
        let session_id_rotation_handle = Self::spawn_session_id_rotator(inner.clone());

        Self {
            inner,
            screen_event_handle,
            broadcast_invalidated_handle,
            instant_on_lost_handle,
            session_id_rotation_handle,
        }
    }

    fn spawn_identity_change_subscriber(
        identity_codec: Arc<dyn Codec>,
        inner: Arc<EngineInnerV2<SM>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if let Err(e) = identity_codec.broadcast_credentials_changed().await {
                    warn!("Identity codec closed broadcast credential change channel: {e}");
                    break;
                };
                info!("Local credentials changed");
                if let Err(e) =
                    inner.with_state_manager_and_execute(|sm| sm.on_local_identity_changed()).await
                {
                    warn!("Failed to update medium on local identity change: {e}");
                }
            }
        })
    }

    fn spawn_screen_state_subscriber(
        mut screen_state_watcher: watch::Receiver<ScreenState>,
        inner: Arc<EngineInnerV2<SM>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let screen_state = *screen_state_watcher.borrow_and_update();
                if let Err(e) = inner
                    .with_state_manager_and_execute(|sm| sm.on_screen_state_changed(screen_state))
                    .await
                {
                    warn!(
                        "Failed to update medium on screen state change to {screen_state:?}: {e}"
                    );
                }
                if screen_state_watcher.changed().await.is_err() {
                    warn!("Screen state observer channel closed.");
                    break;
                };
            }
        })
    }

    fn spawn_instant_on_lost_subscriber(
        mut instant_on_lost_start_receiver: mpsc::Receiver<u64>,
        inner: Arc<EngineInnerV2<SM>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(seq_num) = instant_on_lost_start_receiver.recv().await {
                Self::spawn_instant_on_lost_end_timer(inner.clone(), seq_num);
            }
        })
    }

    fn spawn_instant_on_lost_end_timer(inner: Arc<EngineInnerV2<SM>>, seq_num: u64) {
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS)).await;
            if let Err(e) = inner
                .with_state_manager_and_execute(|sm| sm.on_stop_instant_on_lost_adv(seq_num))
                .await
            {
                warn!("Failed to stop instant on-lost advertisement: {e}");
            }
        });
    }

    fn spawn_session_id_rotator(inner: Arc<EngineInnerV2<SM>>) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let sleep_duration = {
                    let mut rng = rand::thread_rng();
                    rng.gen_range(
                        SESSION_ID_ROTATION_INTERVAL_MIN_SECONDS
                            ..=SESSION_ID_ROTATION_INTERVAL_MAX_SECONDS,
                    )
                };
                sleep(Duration::from_secs(sleep_duration)).await;
                if let Err(e) =
                    inner.with_state_manager_and_execute(|sm| sm.on_rotate_session_id()).await
                {
                    warn!("Failed to rotate session ID: {e}");
                }
            }
        })
    }
}

impl<SM: BroadcastEngineStateManager + 'static> EngineInnerV2<SM> {
    async fn with_state_manager_and_execute<F>(
        self: &Arc<Self>,
        f: F,
    ) -> service_registration::Result<()>
    where
        F: FnOnce(&mut SM) -> service_registration::Result<Option<EngineActionV2>>,
    {
        let action = {
            #[allow(clippy::expect_used)]
            let mut state_manager =
                self.state_manager.lock().expect("Broadcast StateManager lock poisoned");
            f(&mut state_manager)?
        };
        if let Some(action) = action {
            self.execute_action(action).await
        } else {
            Ok(())
        }
    }

    async fn execute_action(
        self: &Arc<Self>,
        action: EngineActionV2,
    ) -> service_registration::Result<()> {
        info!("BroadcastEngineV2: execute_action called with action: {action:?}");
        let _lock = self.medium_lock.lock().await;
        match action {
            EngineActionV2::UpdateBroadcast { priority, requests, instant_on_lost_seq_num } => {
                self.update_broadcast(priority, requests, instant_on_lost_seq_num).await
            }
            EngineActionV2::UpdateConnectionServer { server_config } => {
                self.update_connection_servers(server_config).await
            }
        }
    }

    async fn update_broadcast(
        self: &Arc<Self>,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
        instant_on_lost_seq_num: Option<u64>,
    ) -> service_registration::Result<()> {
        if let Some(seq_num) = instant_on_lost_seq_num {
            if self.instant_on_lost_start_sender.send(seq_num).await.is_err() {
                warn!("Instant-on-lost-start receiver dropped, cannot start timer.");
            }
        }

        self.medium_manager
            .update_broadcast(priority, requests)
            .await
            .map_err(service_registration::ServiceRegistrationError::BroadcastMediumUpdateFailure)
    }

    async fn update_connection_servers(
        self: &Arc<Self>,
        server_config: HashMap<ConnectionServerId, ConnectionServerType>,
    ) -> service_registration::Result<()> {
        let server_info = self
            .medium_manager
            .update_connection_server(server_config)
            .await
            .map_err(service_registration::ServiceRegistrationError::ServerConfigFailure)?;

        if let Some(action) = {
            #[allow(clippy::expect_used)]
            let mut state_manager = self.state_manager.lock().expect("StateManager lock poisoned");
            state_manager.on_server_info_changed(server_info)
        }? {
            info!("BroadcastEngineV2: executing action from on_server_info_changed: {action:?}");
            match action {
                EngineActionV2::UpdateBroadcast { priority, requests, instant_on_lost_seq_num } => {
                    self.update_broadcast(priority, requests, instant_on_lost_seq_num).await?;
                }
                EngineActionV2::UpdateConnectionServer { .. } => {
                    unreachable!("StateManager requested a server update in response to a server info change.")
                }
            }
        }
        Ok(())
    }
}
