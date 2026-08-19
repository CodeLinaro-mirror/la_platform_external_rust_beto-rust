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

use crate::api::{ClientSessionId, DeviceInfo, DeviceToDeviceError, PinCompareHandler, Session};
use crate::session::transport::{ClientPeerTransport, ServerPeerTransport};
use async_trait::async_trait;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) enum PeerTransportWrapper {
    Client(Arc<dyn ClientPeerTransport>),
    Server(Arc<dyn ServerPeerTransport>),
}

pub(super) struct PinCompareHandlerImpl<S: Session + ?Sized> {
    client_session_id: ClientSessionId,
    device_info: DeviceInfo,
    pin_code: String,
    session: Box<S>,
    unsecured_metadata: Option<Vec<u8>>,
    transport: PeerTransportWrapper,
    connection_update_receiver:
        Option<tokio::sync::oneshot::Receiver<Result<(), crate::session::SessionError>>>,
    cancellation_token: CancellationToken,
    #[allow(dead_code)]
    // Keep the comparer alive to maintain the background task running.
    // PinCodeCompareInitiator and PinCodeCompareResponder abort their tasks on drop.
    pin_code_comparer: Box<dyn std::any::Any + Send + Sync>,
}

impl<S: Session + ?Sized> std::fmt::Debug for PinCompareHandlerImpl<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinCompareHandlerImpl")
            .field("pin_code", &self.pin_code)
            .finish_non_exhaustive()
    }
}

impl<S: Session + ?Sized> PinCompareHandlerImpl<S> {
    pub(super) fn new(
        pin_code: String,
        session: Box<S>,
        unsecured_metadata: Option<Vec<u8>>,
        transport: PeerTransportWrapper,
        connection_update_receiver: Option<
            tokio::sync::oneshot::Receiver<Result<(), crate::session::SessionError>>,
        >,
        cancellation_token: CancellationToken,
        pin_code_comparer: Box<dyn std::any::Any + Send + Sync>,
    ) -> Self {
        let client_session_id = session.client_session_id().clone();
        Self {
            client_session_id,
            device_info: Default::default(),
            pin_code,
            session,
            unsecured_metadata,
            transport,
            connection_update_receiver,
            cancellation_token,
            pin_code_comparer,
        }
    }
}

#[async_trait]
impl<S: Session + ?Sized> PinCompareHandler<Box<S>> for PinCompareHandlerImpl<S> {
    fn client_session_id(&self) -> &ClientSessionId {
        &self.client_session_id
    }

    fn device_info(&self) -> &DeviceInfo {
        &self.device_info
    }

    fn pin_code(&self) -> &str {
        self.pin_code.as_str()
    }

    fn unsecured_metadata(&self) -> Option<&[u8]> {
        self.unsecured_metadata.as_deref()
    }

    async fn accept(self: Box<Self>) -> Result<Box<S>, DeviceToDeviceError> {
        match &self.transport {
            PeerTransportWrapper::Client(t) => {
                t.on_pin_compare_accepted().await.map_err(crate::session::SessionError::from)?;
            }
            PeerTransportWrapper::Server(t) => {
                t.on_pin_compare_accepted().await.map_err(crate::session::SessionError::from)?;
            }
        }
        // Wait for the connection constraints update to complete.
        if let Some(rx) = self.connection_update_receiver {
            tokio::select! {
                res = rx => {
                    res.map_err(|_| {
                        crate::session::SessionError::Internal(
                            "oneshot rx for connection update cancelled".into(),
                        )
                    })??;
                }
                _ = self.cancellation_token.cancelled() => {
                    return Err(DeviceToDeviceError::Cancelled);
                }
            }
        }
        Ok(self.session)
    }

    async fn reject(self: Box<Self>) {
        match &self.transport {
            PeerTransportWrapper::Client(t) => t.on_pin_compare_rejected().await,
            PeerTransportWrapper::Server(t) => t.on_pin_compare_rejected().await,
        }
    }
}
