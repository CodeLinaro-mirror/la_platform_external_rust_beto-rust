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

use crate::broadcast::{BroadcastEngine, BroadcastEngineRequest, BroadcastError};

use crate::connection::CommunicationProtocol;
use crate::discovery::fast_init_adv::{DiscoveryType, FastInitAdv};
use crate::medium::{
    BroadcastMediumRequest, BroadcastPriority, ConnectionServerId, ConnectionServerType,
    MediumManager,
};
use crate::system_state::{ScreenState, SystemStateProvider};
use crate::DeviceCapability;
use async_trait::async_trait;
use common::data_elements::ServiceId;
use identity_codec::api::Codec;
use log::{info, warn};
use rand::Rng;
use state_manager::StateManager;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio::time::sleep;

mod broadcast_session_id_rotation;
mod instant_on_lost;
mod scheme_encoder;
mod server_config;
mod state_manager;

const INSTANT_ON_LOST_PERIOD_MS: u64 = 3000;
const INSTANT_ON_LOST_CHANNEL_SIZE: usize = 40;
pub(super) const BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS: u64 = 15 * 60;
const SESSION_ID_ROTATION_INTERVAL_MIN_SECONDS: u64 = 12 * 60;
const SESSION_ID_ROTATION_INTERVAL_MAX_SECONDS: u64 = 15 * 60;

/// The internal implementation of the `BroadcastEngine`.
///
/// This struct orchestrates system events (e.g., screen state, identity changes) and client
/// requests, translating them into high-level actions for the `StateManager`. The `StateManager`
/// then determines the specific medium operations (e.g., BLE advertisements) for the
/// `MediumManager` to execute.
pub(crate) struct BroadcastEngineImpl {
    inner: Arc<EngineInner>,
    /// Handle to the background task that monitors screen state changes.
    screen_event_handle: JoinHandle<()>,
    /// Handle to the background task that listens for local identity credential invalidations.
    broadcast_invalidated_handle: JoinHandle<()>,
    /// Handle to the background task that manages "Instant On-Lost" advertisement timers.
    instant_on_lost_handle: JoinHandle<()>,
    /// Handle to the background task that rotates the broadcast session ID.
    session_id_rotation_handle: JoinHandle<()>,
}

/// `EngineInner` contains the shared state of the `BroadcastEngineImpl`, designed to be safely
/// accessed from multiple asynchronous tasks.
///
/// It holds the core components like the `StateManager` and `MediumManager`, and uses an
/// `AsyncMutex` (`medium_lock`) to ensure that all operations that modify the physical state of
/// the mediums (like starting/stopping advertisements or connection servers) are executed
/// atomically. This prevents race conditions and ensures that the engine's state remains
/// consistent.
struct EngineInner {
    /// Serializes all operations that modify physical mediums (e.g., starting advertisements,
    /// configuring connection servers). This is crucial for ensuring atomic, multistep
    /// operations, such as starting a server and then updating an advertisement with its port.
    medium_lock: AsyncMutex<()>,
    /// The central, synchronous state machine that holds the core broadcasting logic.
    /// It is wrapped in a `Mutex` for safe access from concurrent tasks.
    state_manager: Arc<Mutex<StateManager>>,
    /// Manages all physical communication mediums (e.g., BLE, Wi-Fi).
    medium_manager: Arc<dyn MediumManager>,
    /// A channel for initiating "Instant On-Lost" advertisements.
    instant_on_lost_start_sender: mpsc::Sender<u64>,
}

impl Drop for BroadcastEngineImpl {
    fn drop(&mut self) {
        // Abort all background tasks when the engine is dropped.
        self.screen_event_handle.abort();
        self.broadcast_invalidated_handle.abort();
        self.instant_on_lost_handle.abort();
        self.session_id_rotation_handle.abort();
    }
}

#[async_trait]
impl BroadcastEngine for BroadcastEngineImpl {
    async fn set_request(&self, request: BroadcastEngineRequest) -> Result<(), BroadcastError> {
        info!("BroadcastEngine: set_request called with request: {request:?}");
        self.inner.with_state_manager_and_execute(|sm| sm.update_request(request)).await
    }

    async fn broadcast_bandwidth_upgrade(&self) -> Result<(), BroadcastError> {
        todo!()
    }

    async fn fast_init_detected(&self, service_ids: HashSet<ServiceId>) {
        info!("Fast init detected: {service_ids:?}");
        if let Err(e) =
            self.inner.with_state_manager_and_execute(|sm| sm.fast_init_detected(service_ids)).await
        {
            warn!("Fast init detected, medium change failed: {e}");
        }
    }

    async fn fast_init_not_detected(&self) {
        if let Err(e) =
            self.inner.with_state_manager_and_execute(|sm| sm.fast_init_not_detected()).await
        {
            warn!("Fast init not detected, medium change failed: {e}");
        }
    }
}

#[async_trait]
impl FastInitAdv for BroadcastEngineImpl {
    async fn set_fast_init_adv(
        &self,
        service_ids: HashSet<ServiceId>,
        discovery_type: DiscoveryType,
        required_capabilities: HashSet<DeviceCapability>,
    ) {
        if let Err(e) = self
            .inner
            .with_state_manager_and_execute(|sm| {
                sm.enable_fast_init_adv(service_ids, discovery_type, required_capabilities)
            })
            .await
        {
            warn!("Enabling fast init advertisement failed: {e}");
        }
    }

    async fn disable_fast_init_adv(&self) {
        if let Err(e) =
            self.inner.with_state_manager_and_execute(|sm| sm.disable_fast_init_adv()).await
        {
            warn!("Disabling fast init advertisement failed: {e}");
        }
    }
}

/// Defines the concrete actions the `StateManager` can instruct the `BroadcastEngine` to perform.
///
/// This enum is the "output" of the state machine. The `StateManager` returns one of these
/// actions, which the `BroadcastEngine` is responsible for executing.
#[derive(Eq, PartialEq, Debug)]
enum EngineAction {
    /// Instructs the engine to update broadcast advertisements via the `MediumManager`.
    UpdateBroadcast {
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
        instant_on_lost_seq_num: Option<u64>,
    },
    /// Instructs the engine to update the connection server setup via the `MediumManager`.
    UpdateConnectionServer {
        server_config: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    },
}

impl BroadcastEngineImpl {
    /// Creates a new `BroadcastEngineImpl` and spawns its background tasks.
    pub(crate) fn new(
        identity_codec: Arc<dyn Codec>,

        medium_manager: Arc<dyn MediumManager>,
        system_state_provider: Arc<dyn SystemStateProvider>,
    ) -> Self {
        let state_manager = StateManager::new(medium_manager.clone(), identity_codec.clone());

        let (instant_on_lost_start_sender, instant_on_lost_start_receiver) =
            mpsc::channel(INSTANT_ON_LOST_CHANNEL_SIZE);
        let inner = Arc::new(EngineInner {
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

    /// Spawns a background task that listens for local identity credential invalidations
    /// and triggers a state update.
    fn spawn_identity_change_subscriber(
        identity_codec: Arc<dyn Codec>,
        inner: Arc<EngineInner>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if let Err(e) = identity_codec.discovery_credentials_changed().await {
                    warn!("Identity codec closed broadcast credential change channel: {e}");
                    break;
                };
                info!("Local credentials changed");
                if let Err(e) =
                    inner.with_state_manager_and_execute(|sm| sm.local_identity_changed()).await
                {
                    warn!("Failed to update medium on local identity change: {e}");
                }
            }
        })
    }

    /// Spawns a background task that listens for screen on/off events and updates the `StateManager`.
    fn spawn_screen_state_subscriber(
        mut screen_state_watcher: watch::Receiver<ScreenState>,
        inner: Arc<EngineInner>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let screen_state = *screen_state_watcher.borrow_and_update();
                if let Err(e) = inner
                    .with_state_manager_and_execute(|sm| sm.screen_state_changed(screen_state))
                    .await
                {
                    warn!(
                        "Failed to update medium on screen state change to {screen_state:?}: {e}",
                    );
                }
                if screen_state_watcher.changed().await.is_err() {
                    warn!("Screen state observer channel closed.");
                    break;
                };
            }
        })
    }

    /// Spawns a background task that listens for requests to start "Instant On-Lost"
    /// advertisement timers. When a request is received, it spawns a short-lived task
    /// to handle the timer.
    fn spawn_instant_on_lost_subscriber(
        mut instant_on_lost_start_receiver: mpsc::Receiver<u64>,
        inner: Arc<EngineInner>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(seq_num) = instant_on_lost_start_receiver.recv().await {
                Self::spawn_instant_on_lost_end_timer(inner.clone(), seq_num);
            }
        })
    }

    /// Spawns a task that waits for the on-lost period to elapse, then tells the `StateManager`
    /// to stop the temporary advertisement.
    fn spawn_instant_on_lost_end_timer(inner: Arc<EngineInner>, seq_num: u64) {
        // Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS)).await;
            if let Err(e) = inner
                .with_state_manager_and_execute(|sm| sm.stop_instant_on_lost_adv(seq_num))
                .await
            {
                warn!("Failed to stop instant on-lost advertisement: {e}");
            }
        });
    }

    fn spawn_session_id_rotator(inner: Arc<EngineInner>) -> JoinHandle<()> {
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
                    inner.with_state_manager_and_execute(|sm| sm.rotate_session_id()).await
                {
                    warn!("Failed to rotate session ID: {e}");
                }
            }
        })
    }
}

impl EngineInner {
    /// Locks the state manager, applies a state-mutating function, and executes any
    /// resulting `EngineAction`. This ensures that state changes are processed atomically
    /// and result in the correct medium operations, all while holding the necessary locks
    /// to prevent race conditions.
    async fn with_state_manager_and_execute<F>(self: &Arc<Self>, f: F) -> Result<(), BroadcastError>
    where
        F: FnOnce(&mut StateManager) -> Result<Option<EngineAction>, BroadcastError>,
    {
        let action = {
            f(
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                &mut self.state_manager.lock().expect("Broadcast StateManager lock poisoned"),
            )?
        };
        if let Some(action) = action {
            self.execute_action(action).await
        } else {
            Ok(())
        }
    }

    /// Executes a given `EngineAction`, ensuring that medium operations are serialized
    /// by acquiring the `medium_lock`. This is the single point where all medium-modifying
    /// operations are initiated.
    async fn execute_action(self: &Arc<Self>, action: EngineAction) -> Result<(), BroadcastError> {
        info!("BroadcastEngine: execute_action called with action: {action:?}");
        // Hold the medium operation lock for the duration of the action.
        let _lock = self.medium_lock.lock().await;
        match action {
            EngineAction::UpdateBroadcast { priority, requests, instant_on_lost_seq_num } => {
                self.update_broadcast(priority, requests, instant_on_lost_seq_num).await
            }
            EngineAction::UpdateConnectionServer { server_config: server_types } => {
                self.update_connection_servers(server_types).await
            }
        }
    }

    /// Updates the current broadcasts and handles any "Instant On-Lost" advertisement requests.
    async fn update_broadcast(
        self: &Arc<Self>,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
        instant_on_lost_seq_num: Option<u64>,
    ) -> Result<(), BroadcastError> {
        info!(
            "BroadcastEngine: update_broadcast called with priority: {priority:?}, requests: {requests:?}"
        );
        if let Some(seq_num) = instant_on_lost_seq_num {
            if self.instant_on_lost_start_sender.send(seq_num).await.is_err() {
                warn!("Instant-on-lost-start receiver dropped, cannot start timer.");
            }
        }

        self.medium_manager
            .update_broadcast(priority, requests)
            .await
            .map_err(BroadcastError::BroadcastMediumUpdateFailure)
    }

    /// Updates the connection servers and feeds the resulting server info back into the
    /// `StateManager`, potentially triggering a broadcast update.
    async fn update_connection_servers(
        self: &Arc<Self>,
        server_types: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    ) -> Result<(), BroadcastError> {
        let server_info = self
            .medium_manager
            .update_connection_server(server_types)
            .await
            .map_err(BroadcastError::ServerConfigFailure)?;

        // After the servers are updated, immediately feed the new server info (e.g., the assigned
        // TCP port) back into the state manager. This is done while still holding the `medium_lock`.
        if let Some(action) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut state_manager = self.state_manager.lock().expect("StateManager lock poisoned");
            state_manager.server_info_changed(server_info)
        }? {
            match action {
                // After updating servers, the state manager may immediately determine that
                // advertisements need to be updated with the new server info (e.g., port numbers).
                EngineAction::UpdateBroadcast { priority, requests, instant_on_lost_seq_num } => {
                    self.update_broadcast(priority, requests, instant_on_lost_seq_num).await?;
                }
                EngineAction::UpdateConnectionServer { .. } => {
                    // This is unreachable because the state manager should not request another
                    // server update in direct response to a `server_info_changed` call. It should
                    // only trigger a broadcast update.
                    unreachable!("StateManager requested a server update in response to a server info change.")
                }
            }
        }
        Ok(())
    }
}

#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[cfg(test)]
mod tests;
