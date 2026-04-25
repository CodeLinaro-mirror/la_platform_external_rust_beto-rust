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

use crate::api::{QrCodeData, ServiceConfig, ServiceId, VisibilityScope};
use crate::broadcast::wakeup_scan::{WakeupScan, WakeupScanState};
use crate::service_registration::{
    ActiveServiceConfig, BroadcastEngineV2, ServiceInfo, ServiceRegistrationError,
    ServiceRegistrationManagerV2,
};
use crate::DiscoveryProtocol;
use async_trait::async_trait;
use log::warn;
use std::cmp::min;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{oneshot, watch, Mutex as TokioMutex};
use tokio::task::JoinHandle;

const TEMP_PUBLIC_VISIBILITY_DURATION: Duration = Duration::from_secs(600);
pub(crate) struct ServiceRegistrationManagerV2Impl {
    inner: Arc<ManagerInner>,
    wakeup_scan_task: JoinHandle<()>,
}

impl Drop for ServiceRegistrationManagerV2Impl {
    fn drop(&mut self) {
        self.wakeup_scan_task.abort();
    }
}

struct ServiceRegistration {
    config: ServiceConfig,
    unsecured_metadata: Option<Vec<u8>>,
    temp_public_visibility_cancellation: Option<oneshot::Sender<()>>,
}

struct ManagerInner {
    broadcast_engine: Arc<dyn BroadcastEngineV2>,
    wakeup_scan: Arc<dyn WakeupScan>,

    // Consolidated State
    registrations: RwLock<HashMap<ServiceId, ServiceRegistration>>,

    // Senders for observers
    active_service_config_sender: watch::Sender<HashMap<ServiceId, ActiveServiceConfig>>,
    registered_discovery_protocol_sender: watch::Sender<HashSet<DiscoveryProtocol>>,
    on_wakeup_observed_sender: watch::Sender<HashSet<ServiceId>>,

    // Global lock for updates to avoid race conditions
    update_lock: TokioMutex<()>,
}

impl ServiceRegistrationManagerV2Impl {
    pub(crate) fn new(
        broadcast_engine: Arc<dyn BroadcastEngineV2>,
        wake_up_scan: Arc<dyn WakeupScan>,
        active_service_config_sender: watch::Sender<HashMap<ServiceId, ActiveServiceConfig>>,
        registered_discovery_protocol_sender: watch::Sender<HashSet<DiscoveryProtocol>>,
    ) -> Self {
        let (on_wakeup_observed_sender, _) = watch::channel(HashSet::new());
        let inner = Arc::new(ManagerInner {
            broadcast_engine,
            wakeup_scan: wake_up_scan.clone(),
            registrations: RwLock::new(HashMap::new()),
            active_service_config_sender,
            registered_discovery_protocol_sender,
            on_wakeup_observed_sender,
            update_lock: TokioMutex::new(()),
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
            .filter(|(_, visibility)| **visibility == VisibilityScope::Everyone)
            .map(|(sid, _)| *sid)
            .collect();
        self.on_wakeup_observed_sender.send_modify(|m| *m = public_wakeups);

        // Notify engine
        self.broadcast_engine.on_wake_up_state_changed(state.clone()).await;

        // Recompute active services and update engine requests
        self.update_active_services(&state).await;
    }

    async fn update_active_services(&self, wake_up_state: &WakeupScanState) {
        let (active_services, engine_requests, all_protocols) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let registrations = self.registrations.read().expect("Poisoned registrations lock");

            // If any config specified use_unsolicited_broadcast, or any registered service are
            // woken up, we broadcast all service IDs with encryption.
            let enable_encrypted_broadcast = registrations
                .values()
                .any(|registration| registration.config.use_unsolicited_broadcast())
                || wake_up_state
                    .service_id_visibility_mapping
                    .keys()
                    .any(|service_id| registrations.contains_key(service_id));

            let mut active_services = HashMap::new();
            let mut engine_requests: HashMap<VisibilityScope, Vec<ServiceInfo>> = HashMap::new();
            let mut all_protocols = HashSet::new();

            for (&service_id, registration) in registrations.iter() {
                let _ = all_protocols.insert(DiscoveryProtocol::Presence {
                    service_id: common::data_elements::ServiceId(service_id.as_u128()),
                });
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
                            .map(|s| crate::service_registration::ServiceSpecificInfo(s.to_vec())),
                    });
                }
            }
            (active_services, engine_requests, all_protocols)
        };

        self.active_service_config_sender.send_modify(|m| *m = active_services);
        let _ = self.registered_discovery_protocol_sender.send(all_protocols);
        if let Err(e) = self.broadcast_engine.set_requests(engine_requests).await {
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
}

#[async_trait]
impl ServiceRegistrationManagerV2 for ServiceRegistrationManagerV2Impl {
    async fn register_service(
        &self,
        config: ServiceConfig,
    ) -> Result<(), ServiceRegistrationError> {
        let _lock = self.inner.update_lock.lock().await;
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
                },
            );
        }

        self.inner.wakeup_scan.enable_wakeup_scan().await;

        let state = self.inner.wakeup_scan.wakeup_scan_state().borrow().clone();
        self.inner.update_active_services(&state).await;
        Ok(())
    }

    async fn unregister_service(&self, service_id: ServiceId) {
        let _lock = self.inner.update_lock.lock().await;

        let registration = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut registrations =
                self.inner.registrations.write().expect("Poisoned registrations lock");
            registrations.remove(&service_id)
        };

        if let Some(registration) = registration {
            if let Some(tx) = registration.temp_public_visibility_cancellation {
                let _ = tx.send(());
            }
            let state = self.inner.wakeup_scan.wakeup_scan_state().borrow().clone();
            self.inner.update_active_services(&state).await;
        }
    }

    async fn request_temporary_public_visibility(
        &self,
        service_id: ServiceId,
    ) -> Result<oneshot::Receiver<()>, ServiceRegistrationError> {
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
        self.inner.handle_cancel_temporary_public_visibility(service_id).await;
    }

    fn get_qr_code_payload(
        &self,
        service_id: ServiceId,
    ) -> Result<QrCodeData, ServiceRegistrationError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let registrations = self.inner.registrations.read().expect("Poisoned registrations lock");
        if !registrations.contains_key(&service_id) {
            return Err(ServiceRegistrationError::NotFound(service_id));
        }
        // TODO: implement QR code generation logic
        Ok(QrCodeData::new(vec![], std::time::SystemTime::now()))
    }

    fn on_qr_code_payload(&self, _service_id: ServiceId, _data: QrCodeData) {
        // TODO: implement on_qr_code_payload logic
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
}
