// Copyright 2026 Google LLC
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

use super::cache::ServiceIdCache;
use crate::api::{OutOfBandDiscoveryPayload, ServiceConfig, ServiceId, VisibilityScope};
use crate::service_registration::engine::INSTANT_ON_LOST_PERIOD_MS;
use crate::service_registration::wakeup_scan::{WakeupScan, WakeupScanState};
use crate::service_registration::{
    ActiveServiceConfig, BroadcastEngine, ServiceInfo, ServiceRegistrationError,
    ServiceRegistrationManager, TemporaryCredentialInfo,
};
use async_trait::async_trait;
use identity_codec::api::{Codec, ServiceSpecificInfo};
use identity_manager::types::IdentityHandle;
use log::{info, warn};
use std::cmp::min;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{oneshot, watch, Mutex as TokioMutex};
use tokio::task::JoinHandle;

const TEMP_PUBLIC_VISIBILITY_DURATION: Duration = Duration::from_secs(600);
const OOB_CONTACT_VISIBILITY_DURATION: Duration = Duration::from_secs(600);
pub(crate) struct ServiceRegistrationManagerImpl {
    inner: Arc<ManagerInner>,
    wakeup_scan_task: JoinHandle<()>,
}

impl Drop for ServiceRegistrationManagerImpl {
    fn drop(&mut self) {
        self.wakeup_scan_task.abort();
    }
}

struct ServiceRegistration {
    config: ServiceConfig,
    unsecured_metadata: Option<Vec<u8>>,
    temp_public_visibility_cancellation: Option<oneshot::Sender<()>>,
    temp_credentials: Vec<IdentityHandle>,
}

struct ManagerInner {
    broadcast_engine: Arc<dyn BroadcastEngine>,
    wakeup_scan: Arc<dyn WakeupScan>,
    codec: Arc<dyn Codec>,

    // Consolidated State
    registrations: RwLock<HashMap<ServiceId, ServiceRegistration>>,

    // Senders for observers
    active_service_config_sender: watch::Sender<HashMap<ServiceId, ActiveServiceConfig>>,
    registered_service_ids_sender: watch::Sender<HashSet<ServiceId>>,
    on_wakeup_observed_sender: watch::Sender<HashSet<ServiceId>>,
    cache: Arc<dyn ServiceIdCache>,

    // Global lock for updates to avoid race conditions
    update_lock: TokioMutex<()>,

    // Generation counter for wakeup scan disable timers
    wakeup_scan_disable_gen: AtomicU64,
}

impl ServiceRegistrationManagerImpl {
    pub(crate) fn new(
        broadcast_engine: Arc<dyn BroadcastEngine>,
        wake_up_scan: Arc<dyn WakeupScan>,
        active_service_config_sender: watch::Sender<HashMap<ServiceId, ActiveServiceConfig>>,
        registered_service_ids_sender: watch::Sender<HashSet<ServiceId>>,
        cache: Arc<dyn ServiceIdCache>,
        codec: Arc<dyn Codec>,
    ) -> Self {
        let (on_wakeup_observed_sender, _) = watch::channel(HashSet::new());
        let inner = Arc::new(ManagerInner {
            broadcast_engine,
            wakeup_scan: wake_up_scan.clone(),
            codec,
            registrations: RwLock::new(HashMap::new()),
            active_service_config_sender,
            registered_service_ids_sender,
            on_wakeup_observed_sender,
            cache,
            update_lock: TokioMutex::new(()),
            wakeup_scan_disable_gen: AtomicU64::new(0),
        });

        let wake_up_scan_task = tokio::spawn(Self::monitor_wake_up_scan(inner.clone()));

        Self { inner, wakeup_scan_task: wake_up_scan_task }
    }

    async fn monitor_wake_up_scan(inner: Arc<ManagerInner>) {
        let mut wake_up_rx = inner.wakeup_scan.wakeup_scan_state();
        loop {
            let state = wake_up_rx.borrow_and_update().clone();
            inner.handle_wake_up_state_change(state).await;
            if wake_up_rx.changed().await.is_err() {
                break;
            }
        }
    }
}

impl ManagerInner {
    async fn handle_wake_up_state_change(&self, state: WakeupScanState) {
        let _lock = self.update_lock.lock().await;

        // Update on_wakeup_observed_sender for public wakeups
        let public_wakeups: HashSet<ServiceId> = state
            .service_id_visibility_mapping
            .iter()
            .filter(|(_, scopes)| scopes.contains(&VisibilityScope::Everyone))
            .map(|(sid, _)| *sid)
            .collect();
        self.on_wakeup_observed_sender.send_modify(|m| *m = public_wakeups);

        // Notify engine
        self.broadcast_engine.on_wake_up_state_changed(state.clone()).await;

        // Recompute active services and update engine requests
        self.update_active_services(&state).await;
    }

    async fn update_active_services(&self, wake_up_state: &WakeupScanState) {
        let (active_services, engine_requests, temp_credentials, registered_service_ids) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let registrations = self.registrations.read().expect("Poisoned registrations lock");

            // If any config specified use_unsolicited_broadcast, or any registered service is
            // woken up by a wakeup signal within its registered visibility scope,
            // we broadcast all service IDs with encryption.
            let enable_encrypted_broadcast = registrations
                .values()
                .any(|registration| registration.config.use_unsolicited_broadcast())
                || wake_up_state.service_id_visibility_mapping.iter().any(
                    |(service_id, active_scopes)| {
                        registrations.get(service_id).is_some_and(|registration| {
                            active_scopes
                                .iter()
                                .any(|scope| *scope <= registration.config.visibility_scope())
                        })
                    },
                );

            let mut active_services = HashMap::new();
            let mut engine_requests: HashMap<VisibilityScope, Vec<ServiceInfo>> = HashMap::new();
            let mut temp_credentials = HashMap::new();
            let mut registered_service_ids = HashSet::new();

            for (&service_id, registration) in registrations.iter() {
                let _ = registered_service_ids.insert(service_id);
                if !registration.temp_credentials.is_empty() {
                    let ssi = registration
                        .config
                        .service_specific_info()
                        .map(|s| ServiceSpecificInfo(s.to_vec()));
                    let _ = temp_credentials.insert(
                        service_id,
                        TemporaryCredentialInfo {
                            handles: registration.temp_credentials.clone(),
                            service_specific_info: ssi,
                        },
                    );
                }
                let config = &registration.config;
                let visibility = if registration.temp_public_visibility_cancellation.is_some() {
                    Some(VisibilityScope::Everyone)
                } else if enable_encrypted_broadcast {
                    // CAP public visibility
                    Some(min(config.visibility_scope(), VisibilityScope::Contacts))
                } else {
                    None
                };

                if let Some(v) = visibility {
                    let metadata = registration.unsecured_metadata.clone();
                    let _ = active_services.insert(
                        service_id,
                        ActiveServiceConfig {
                            visibility_scope: v,
                            authorization_policy: config.authorization_policy(),
                            unsecured_metadata: metadata,
                        },
                    );

                    engine_requests.entry(v).or_default().push(ServiceInfo {
                        service_id,
                        service_specific_info: config
                            .service_specific_info()
                            .map(|s| ServiceSpecificInfo(s.to_vec())),
                    });
                }
            }
            (active_services, engine_requests, temp_credentials, registered_service_ids)
        };

        self.active_service_config_sender.send_modify(|m| *m = active_services);
        let _ = self.registered_service_ids_sender.send(registered_service_ids);
        if let Err(e) = self.broadcast_engine.set_requests(engine_requests, temp_credentials).await
        {
            warn!("Failed to set broadcast engine: {e:?}");
        }
    }

    async fn handle_cancel_temporary_public_visibility(&self, service_id: ServiceId) {
        let _lock = self.update_lock.lock().await;

        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.registrations.write().expect("Poisoned registrations lock");
            if let Some(registration) = registrations.get_mut(&service_id) {
                if let Some(tx) = registration.temp_public_visibility_cancellation.take() {
                    info!(
                        "ServiceRegistrationManagerV2: temporary public visibility expired or cancelled for service {service_id:?}"
                    );
                    let _ = tx.send(());
                } else {
                    return;
                }
            } else {
                return;
            }
        }

        let state = self.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.update_active_services(&state).await;
    }

    async fn register_temporary_credential(
        self: &Arc<Self>,
        service_id: ServiceId,
        handle: IdentityHandle,
    ) -> Result<(), ServiceRegistrationError> {
        let _lock = self.update_lock.lock().await;

        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.registrations.write().expect("Poisoned registrations lock");
            let registration = registrations
                .get_mut(&service_id)
                .ok_or(ServiceRegistrationError::NotFound(service_id))?;
            registration.temp_credentials.push(handle.clone());
        }

        let inner_clone = self.clone();
        let handle_clone = handle.clone();
        drop(tokio::spawn(async move {
            tokio::time::sleep(OOB_CONTACT_VISIBILITY_DURATION).await;
            inner_clone.remove_temporary_credential(service_id, handle_clone).await;
        }));

        let state = self.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.update_active_services(&state).await;

        Ok(())
    }

    async fn remove_temporary_credential(&self, service_id: ServiceId, handle: IdentityHandle) {
        let _lock = self.update_lock.lock().await;

        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.registrations.write().expect("Poisoned registrations lock");
            if let Some(registration) = registrations.get_mut(&service_id) {
                registration.temp_credentials.retain(|h| h.credential_id != handle.credential_id);
            }
        }

        let state = self.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.update_active_services(&state).await;
    }

    async fn handle_disable_wakeup_scan(&self, expected_gen: u64) {
        let _lock = self.update_lock.lock().await;

        // If the generation counter has changed since this disable timer was spawned
        // (e.g., because another service was registered or unregistered during the
        // delay window), this timer is stale. We exit immediately so that only the
        // timer corresponding to the most recent unregistration can disable wakeup
        // scan, preventing an earlier timer from prematurely cutting short a later
        // service's instant-on-lost advertisement.
        if self.wakeup_scan_disable_gen.load(Ordering::SeqCst) != expected_gen {
            return;
        }

        let is_empty = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            self.registrations.read().expect("Poisoned registrations lock").is_empty()
        };

        if is_empty {
            self.wakeup_scan.disable_wakeup_scan().await;
        }
    }
}

#[async_trait]
impl ServiceRegistrationManager for ServiceRegistrationManagerImpl {
    async fn register_service(
        &self,
        config: ServiceConfig,
    ) -> Result<(), ServiceRegistrationError> {
        info!(
            "ServiceRegistrationManagerV2: register_service for service {:?}",
            config.service_id()
        );
        let _lock = self.inner.update_lock.lock().await;
        let _ = self.inner.wakeup_scan_disable_gen.fetch_add(1, Ordering::SeqCst);
        let service_id = config.service_id();

        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.inner.registrations.write().expect("Poisoned registrations lock");
            if registrations.contains_key(&service_id) {
                return Err(ServiceRegistrationError::AlreadyRegistered(service_id));
            }
            let _ = registrations.insert(
                service_id,
                ServiceRegistration {
                    config,
                    unsecured_metadata: None,
                    temp_public_visibility_cancellation: None,
                    temp_credentials: Vec::new(),
                },
            );
        }

        self.record_service_use(service_id);
        self.inner.wakeup_scan.enable_wakeup_scan().await;

        let state = self.inner.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.inner.update_active_services(&state).await;
        Ok(())
    }

    async fn unregister_service(&self, service_id: ServiceId) {
        info!("ServiceRegistrationManagerV2: unregister_service for service {service_id:?}");
        let _lock = self.inner.update_lock.lock().await;

        let (registration, is_empty) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.inner.registrations.write().expect("Poisoned registrations lock");
            let removed = registrations.remove(&service_id);
            (removed, registrations.is_empty())
        };

        if let Some(registration) = registration {
            if let Some(tx) = registration.temp_public_visibility_cancellation {
                let _ = tx.send(());
            }
            if is_empty {
                // Delay disabling wakeup scan by INSTANT_ON_LOST_PERIOD_MS so that
                // the instant-on-lost advertisement can finish broadcasting at High
                // priority without being downgraded to Low priority by an immediate
                // wakeup scan state change.
                let expected_gen =
                    self.inner.wakeup_scan_disable_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let inner_clone = self.inner.clone();
                drop(tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS)).await;
                    inner_clone.handle_disable_wakeup_scan(expected_gen).await;
                }));
            }
            let state = self.inner.wakeup_scan.wakeup_scan_state().borrow().clone();
            self.inner.update_active_services(&state).await;
        }
    }

    async fn request_temporary_public_visibility(
        &self,
        service_id: ServiceId,
    ) -> Result<oneshot::Receiver<()>, ServiceRegistrationError> {
        info!(
            "ServiceRegistrationManagerV2: request_temporary_public_visibility for service {service_id:?}"
        );
        let _lock = self.inner.update_lock.lock().await;

        let (tx, rx) = oneshot::channel();
        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.inner.registrations.write().expect("Poisoned registrations lock");
            let registration = registrations
                .get_mut(&service_id)
                .ok_or(ServiceRegistrationError::NotFound(service_id))?;
            if let Some(old_tx) = registration.temp_public_visibility_cancellation.replace(tx) {
                let _ = old_tx.send(());
            }
        }

        let inner_clone = self.inner.clone();
        drop(tokio::spawn(async move {
            tokio::time::sleep(TEMP_PUBLIC_VISIBILITY_DURATION).await;
            inner_clone.handle_cancel_temporary_public_visibility(service_id).await;
        }));

        let state = self.inner.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.inner.update_active_services(&state).await;

        Ok(rx)
    }

    async fn cancel_temporary_public_visibility(&self, service_id: ServiceId) {
        info!(
            "ServiceRegistrationManagerV2: cancel_temporary_public_visibility for service {service_id:?}"
        );
        self.inner.handle_cancel_temporary_public_visibility(service_id).await;
    }

    async fn get_out_of_band_discovery_payload(
        &self,
        service_id: ServiceId,
    ) -> Result<OutOfBandDiscoveryPayload, ServiceRegistrationError> {
        // Verify service exists
        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let registrations =
                self.inner.registrations.read().expect("Poisoned registrations lock");
            if !registrations.contains_key(&service_id) {
                return Err(ServiceRegistrationError::NotFound(service_id));
            }
        }

        let (payload_str, handle) = self.inner.codec.encode_oob_payload()?;

        self.inner.register_temporary_credential(service_id, handle).await?;
        Ok(OutOfBandDiscoveryPayload::new(payload_str.into_bytes(), std::time::SystemTime::now()))
    }

    async fn on_out_of_band_discovery_payload(
        &self,
        service_id: ServiceId,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<(), ServiceRegistrationError> {
        // Verify service exists
        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let registrations =
                self.inner.registrations.read().expect("Poisoned registrations lock");
            if !registrations.contains_key(&service_id) {
                return Err(ServiceRegistrationError::NotFound(service_id));
            }
        }

        let payload_str = std::str::from_utf8(data.payload())
            .map_err(|_| ServiceRegistrationError::InvalidUtf8Payload)?;
        let handle = self.inner.codec.decode_oob_payload(payload_str)?;
        self.inner.register_temporary_credential(service_id, handle).await?;
        Ok(())
    }

    fn set_unsecured_metadata(&self, service_id: ServiceId, data: Option<Vec<u8>>) {
        {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.inner.registrations.write().expect("Poisoned registrations lock");
            if let Some(registration) = registrations.get_mut(&service_id) {
                registration.unsecured_metadata = data;
            } else {
                return;
            }
        }

        let inner_clone = self.inner.clone();
        drop(tokio::spawn(async move {
            let _lock = inner_clone.update_lock.lock().await;
            let state = inner_clone.wakeup_scan.wakeup_scan_state().borrow().clone();
            inner_clone.update_active_services(&state).await;
        }));
    }

    fn on_wakeup_observed(&self) -> watch::Receiver<HashSet<ServiceId>> {
        self.inner.on_wakeup_observed_sender.subscribe()
    }

    fn record_service_use(&self, service_id: ServiceId) {
        self.inner.cache.record_use(service_id);
    }
}
