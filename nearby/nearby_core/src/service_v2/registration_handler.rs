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

use crate::api::{
    DeviceToDeviceError, QrCodeData, RegisteredService, ServerAuthenticationResult, ServiceId,
};
use crate::service_registration::ServiceRegistrationManagerV2;
#[cfg(feature = "session_v2")]
use crate::session::ServerSessionManager;
#[cfg(feature = "session_v1")]
use crate::session::SessionManagerV1;
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::sync::watch::Receiver;
use tokio::task::JoinHandle;

/// Implementation of [`RegisteredService`] that manages a local service registration.
#[derive(Clone)]
pub(crate) struct RegisteredServiceImpl {
    service_id: ServiceId,
    registration_manager: Arc<dyn ServiceRegistrationManagerV2>,
    #[cfg(feature = "session_v1")]
    session_manager: Arc<dyn SessionManagerV1>,
    #[cfg(feature = "session_v2")]
    session_manager: Arc<dyn ServerSessionManager>,
    wakeup_monitoring_task: Arc<JoinHandle<()>>,
    wakeup_receiver: Receiver<bool>,
}

impl Drop for RegisteredServiceImpl {
    fn drop(&mut self) {
        if Arc::strong_count(&self.wakeup_monitoring_task) == 1 {
            self.wakeup_monitoring_task.abort();
        }
    }
}

impl RegisteredServiceImpl {
    /// Creates a new `RegisteredServiceImpl`.
    pub fn new(
        service_id: ServiceId,
        registration_manager: Arc<dyn ServiceRegistrationManagerV2>,
        #[cfg(feature = "session_v1")] session_manager: Arc<dyn SessionManagerV1>,
        #[cfg(feature = "session_v2")] session_manager: Arc<dyn ServerSessionManager>,
    ) -> Self {
        let mut manager_receiver = registration_manager.on_wakeup_observed();
        let (tx, rx) = tokio::sync::watch::channel(manager_receiver.borrow().contains(&service_id));
        let wakeup_monitoring_task = tokio::spawn(async move {
            loop {
                let observed = manager_receiver.borrow_and_update().contains(&service_id);
                tx.send_modify(|m| *m = observed);
                if manager_receiver.changed().await.is_err() {
                    break;
                }
            }
        });
        Self {
            service_id,
            registration_manager,
            session_manager,
            wakeup_monitoring_task: Arc::new(wakeup_monitoring_task),
            wakeup_receiver: rx,
        }
    }
}

#[async_trait]
impl RegisteredService for RegisteredServiceImpl {
    fn box_clone(&self) -> Box<dyn RegisteredService> {
        Box::new(self.clone())
    }

    async fn request_temporary_public_visibility(
        &self,
    ) -> Result<oneshot::Receiver<()>, DeviceToDeviceError> {
        self.registration_manager
            .request_temporary_public_visibility(self.service_id)
            .await
            .map_err(|e| DeviceToDeviceError::ServiceRegistrationFailure(e.to_string()))
    }

    async fn cancel_temporary_public_visibility(&self) {
        self.registration_manager.cancel_temporary_public_visibility(self.service_id).await;
    }

    async fn next_session(&self) -> Option<ServerAuthenticationResult> {
        self.session_manager.next_server_session(self.service_id).await
    }

    #[allow(clippy::expect_used)]
    fn get_qr_code_payload(&self) -> QrCodeData {
        self.registration_manager
            .get_qr_code_payload(self.service_id)
            .expect("Service must be registered")
    }

    fn on_qr_code_payload(&self, data: QrCodeData) {
        self.registration_manager.on_qr_code_payload(self.service_id, data);
    }

    fn set_unsecured_metadata(&self, data: Option<Vec<u8>>) {
        self.registration_manager.set_unsecured_metadata(self.service_id, data);
    }

    fn on_wakeup_observed(&self) -> Receiver<bool> {
        self.wakeup_receiver.clone()
    }

    async fn unregister(self: Box<Self>) {
        self.registration_manager.unregister_service(self.service_id).await;
    }
}
