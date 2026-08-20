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

use super::super::client_session::{
    PendingClientSession, SessionCloseReason, SessionConnectionEvent,
};
use super::super::DeviceSession;
use crate::discovery::IdentityHandle;
use crate::medium::ConnectionMedium;
use crate::session::v0_3::transport::IncomingQuicConnection;
use crate::session::v0_3::transport::PinCode;
use crate::session::SessionError;
use crate::ServerAuthenticationResult;
use crate::{
    AuthenticationResult, ClientSession, ClientSessionId, DeviceInfo, DeviceToDeviceError,
    HttpRequest, HttpResponse, OptimizationProfile, SessionConfig, WebTransportSession,
};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

#[derive(Clone, Default)]
struct FakeConnectedDeviceSession {
    remove_called: Arc<std::sync::Mutex<Option<(u64, bool)>>>,
    accept_called: Arc<std::sync::Mutex<Option<(u64, bool)>>>,
}

#[async_trait::async_trait]
impl DeviceSession for FakeConnectedDeviceSession {
    async fn create_session(
        self: Arc<Self>,
        _service_id: ServiceId,
        _identity_handle: Option<IdentityHandle>,
        _optimization_profile: OptimizationProfile,
        _session_config: SessionConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError> {
        todo!()
    }

    async fn remove_session(&self, session_id: u64, is_cancel: bool) {
        *self.remove_called.lock().unwrap() = Some((session_id, is_cancel));
    }

    async fn send_http_request(
        &self,
        _session_id: u64,
        _request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError> {
        todo!()
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        todo!()
    }

    async fn accept_session(self: Arc<Self>, session_id: u64) -> Result<(), SessionError> {
        *self.accept_called.lock().unwrap() = Some((session_id, true));
        Ok(())
    }

    async fn inject_incoming_quic_connection(
        &self,
        _medium: ConnectionMedium,
        _quic_connection: Box<dyn IncomingQuicConnection>,
    ) {
    }

    fn take_incoming_client_session_receiver(
        &self,
    ) -> Option<mpsc::Receiver<Option<(ServiceId, ServerAuthenticationResult)>>> {
        None
    }

    fn active_state(&self) -> tokio::sync::watch::Receiver<bool> {
        tokio::sync::watch::channel(true).1
    }
}

#[tokio::test]
async fn test_pending_client_session_cancellation() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let cancellation_token = CancellationToken::new();
    let (_event_tx, event_rx) = mpsc::channel(5);

    let pending = PendingClientSession::new(
        session_id,
        service_id,
        fake_device.clone(),
        SessionConfig::default(),
        cancellation_token.clone(),
        event_rx,
        DeviceInfo::default(),
    );

    // Cancel the token first
    cancellation_token.cancel();

    // Call wait_for_result and check it returns Cancelled error, and remove_session is invoked
    let result = pending.wait_for_result().await;
    assert!(matches!(result, Err(SessionError::Cancelled)));
    assert_eq!(*fake_device.remove_called.lock().unwrap(), Some((session_id, true)));
}

#[tokio::test]
async fn test_pending_client_session_pin_code_required_accept() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let cancellation_token = CancellationToken::new();
    let (event_tx, event_rx) = mpsc::channel(5);

    let pending = PendingClientSession::new(
        session_id,
        service_id,
        fake_device.clone(),
        SessionConfig::default(),
        cancellation_token,
        event_rx,
        DeviceInfo::default(),
    );

    let send_res = event_tx
        .send(SessionConnectionEvent::PinCodeRequired {
            pin_code: PinCode("1234".to_string()),
            unsecured_metadata: Some(vec![1, 2, 3]),
        })
        .await;
    assert!(send_res.is_ok());

    let result = pending.wait_for_result().await;
    assert!(result.is_ok());
    let pin_compare_handler = match result {
        Ok(AuthenticationResult::PinCodeCompareRequired { pin_compare_handler }) => {
            pin_compare_handler
        }
        _ => panic!("Expected PinCodeCompareRequired result"),
    };

    assert_eq!(pin_compare_handler.pin_code(), "1234");
    assert_eq!(pin_compare_handler.unsecured_metadata(), Some(&[1, 2, 3][..]));
    assert_eq!(pin_compare_handler.client_session_id(), &ClientSessionId::from(session_id));
    assert_eq!(pin_compare_handler.device_info(), &DeviceInfo::default());

    // Send Authenticated event to complete pin compare accept flow
    let _ = event_tx.send(SessionConnectionEvent::Authenticated { unsecured_metadata: None }).await;

    // Test accept on the handler
    let accepted_session = match pin_compare_handler.accept().await {
        Ok(session) => session,
        Err(e) => panic!("Expected accept to succeed, got {e:?}"),
    };
    assert_eq!(accepted_session.client_session_id(), &ClientSessionId::from(session_id));

    let mut accept_called_guard =
        fake_device.accept_called.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(accept_called_guard.take(), Some((session_id, true)));
}

#[tokio::test]
async fn test_pending_client_session_pin_code_required_reject() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let cancellation_token = CancellationToken::new();
    let (event_tx, event_rx) = mpsc::channel(5);

    let pending = PendingClientSession::new(
        session_id,
        service_id,
        fake_device.clone(),
        SessionConfig::default(),
        cancellation_token,
        event_rx,
        DeviceInfo::default(),
    );

    let send_res = event_tx
        .send(SessionConnectionEvent::PinCodeRequired {
            pin_code: PinCode("1234".to_string()),
            unsecured_metadata: Some(vec![1, 2, 3]),
        })
        .await;
    assert!(send_res.is_ok());

    let result = pending.wait_for_result().await;
    assert!(result.is_ok());
    let pin_compare_handler = match result {
        Ok(AuthenticationResult::PinCodeCompareRequired { pin_compare_handler }) => {
            pin_compare_handler
        }
        _ => panic!("Expected PinCodeCompareRequired result"),
    };

    // Test reject on the handler
    pin_compare_handler.reject().await;

    let mut remove_called_guard =
        fake_device.remove_called.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(remove_called_guard.take(), Some((session_id, false)));
}

#[tokio::test]
async fn test_pending_client_session_authenticated() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let cancellation_token = CancellationToken::new();
    let (event_tx, event_rx) = mpsc::channel(5);

    let pending = PendingClientSession::new(
        session_id,
        service_id,
        fake_device.clone(),
        SessionConfig::default(),
        cancellation_token,
        event_rx,
        DeviceInfo::default(),
    );

    event_tx
        .send(SessionConnectionEvent::Authenticated { unsecured_metadata: Some(vec![4, 5, 6]) })
        .await
        .unwrap();

    let result = pending.wait_for_result().await.unwrap();
    if let AuthenticationResult::Authenticated { session, pin_code, unsecured_metadata } = result {
        assert_eq!(session.client_session_id(), &ClientSessionId::from(session_id));
        assert_eq!(pin_code, None);
        assert_eq!(unsecured_metadata, Some(vec![4, 5, 6]));
    } else {
        panic!("Expected Authenticated result");
    }
}

#[tokio::test]
async fn test_client_session_impl_closed_by_peer() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let (event_tx, event_rx) = mpsc::channel(5);

    let _session = super::super::client_session::ClientSessionImpl::new(
        session_id,
        service_id,
        SessionConfig::default(),
        fake_device.clone(),
        event_rx,
    );

    // Send ClosedByPeer event
    let send_res =
        event_tx.send(SessionConnectionEvent::Closed(SessionCloseReason::ClosedByPeer)).await;
    assert!(send_res.is_ok());

    // Wait for the background monitor task to process the event (instantly under virtual clock)
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    let remove_called = *fake_device.remove_called.lock().unwrap_or_else(|e| e.into_inner());

    assert_eq!(remove_called, Some((session_id, false)));
}

#[tokio::test]
async fn test_client_session_impl_connection_failure() {
    let session_id = 1234u64;
    let service_id = ServiceId::from_u128(1);
    let fake_device = Arc::new(FakeConnectedDeviceSession::default());
    let (event_tx, event_rx) = mpsc::channel(5);

    let _session = super::super::client_session::ClientSessionImpl::new(
        session_id,
        service_id,
        SessionConfig::default(),
        fake_device.clone(),
        event_rx,
    );

    // Send ConnectionFailed event
    let send_res = event_tx
        .send(SessionConnectionEvent::Closed(SessionCloseReason::ConnectionFailed(
            SessionError::Internal("test failure".into()),
        )))
        .await;
    assert!(send_res.is_ok());

    // Wait for the background monitor task to process the event (instantly under virtual clock)
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    let remove_called = *fake_device.remove_called.lock().unwrap_or_else(|e| e.into_inner());

    assert_eq!(remove_called, Some((session_id, false)));
}
