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

use crate::medium::ConnectionMedium;
use crate::session::v0_3::transport::control::*;
use crate::session::v0_3::transport::quic_connection::{
    IncomingQuicConnection, OutgoingQuicConnection, QuicConnection,
};
use crate::session::v0_3::transport::TransportError;
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use up_wire_proto::proto::v0_3::ControlFrame;

struct TestQuicConn {
    rx: std::sync::Mutex<Option<mpsc::Receiver<ControlFrame>>>,
    tx: mpsc::Sender<ControlFrame>,
    sent_frames: Arc<std::sync::Mutex<Vec<ControlFrame>>>,
    should_fail_send: std::sync::atomic::AtomicBool,
}

impl TestQuicConn {
    fn new() -> (Self, mpsc::Sender<ControlFrame>, Arc<std::sync::Mutex<Vec<ControlFrame>>>) {
        let (frame_tx, frame_rx) = mpsc::channel(16);
        let sent_frames = Arc::new(std::sync::Mutex::new(Vec::new()));
        (
            Self {
                rx: std::sync::Mutex::new(Some(frame_rx)),
                tx: frame_tx.clone(),
                sent_frames: sent_frames.clone(),
                should_fail_send: std::sync::atomic::AtomicBool::new(false),
            },
            frame_tx,
            sent_frames,
        )
    }

    fn set_should_fail(&self, fail: bool) {
        self.should_fail_send.store(fail, std::sync::atomic::Ordering::Relaxed);
    }
}

fn get_sent_count(sent_frames: &Arc<std::sync::Mutex<Vec<ControlFrame>>>) -> usize {
    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
    #[allow(clippy::unwrap_used)]
    sent_frames.lock().unwrap().len()
}

#[async_trait]
impl QuicConnection for TestQuicConn {
    fn connection_medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }
    fn tls_auth_status(&self) -> crate::session::v0_3::transport::quic_connection::TlsAuthStatus {
        crate::session::v0_3::transport::quic_connection::TlsAuthStatus::MutualRpkAuthenticated
    }
    fn active_state(&self) -> tokio::sync::watch::Receiver<bool> {
        let (_, rx) = tokio::sync::watch::channel(true);
        rx
    }
    async fn export_keying_material(
        &self,
        _label: &str,
        _context: &[u8],
        _length: usize,
    ) -> Result<Vec<u8>, TransportError> {
        unimplemented!()
    }
    fn take_control_frame_rx(&self) -> Option<mpsc::Receiver<ControlFrame>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        self.rx.lock().unwrap().take()
    }
    async fn send_control_frame(
        &self,
        frame: ControlFrame,
    ) -> Result<(), crate::session::v0_3::transport::TransportError> {
        if self.should_fail_send.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(crate::session::v0_3::transport::TransportError::ConnectionBroken(
                "Failed".into(),
            ));
        }
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        self.sent_frames.lock().unwrap().push(frame);
        Ok(())
    }
}

#[async_trait]
impl IncomingQuicConnection for TestQuicConn {
    async fn get_server_transport(
        &self,
    ) -> Result<
        Option<Box<dyn crate::session::v0_3::transport::ServerPeerTransport>>,
        crate::session::SessionError,
    > {
        unimplemented!()
    }
}

#[async_trait]
impl OutgoingQuicConnection for TestQuicConn {
    async fn get_client_transport(
        &self,
    ) -> Result<
        Box<dyn crate::session::v0_3::transport::ClientPeerTransport>,
        crate::session::SessionError,
    > {
        unimplemented!()
    }
}

#[tokio::test]
async fn test_control_channel_init_incoming_only() {
    let (inc_conn, _inc_tx, sent_frames) = TestQuicConn::new();
    let inc_arc: Arc<dyn IncomingQuicConnection> = Arc::new(inc_conn);
    let channel = ControlChannel::new(None, Some(inc_arc));

    let req = ControlRequest::new(
        Some(10),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    assert!(channel.send_request(req).await.is_ok());
    assert_eq!(get_sent_count(&sent_frames), 1);
}

#[tokio::test]
async fn test_control_channel_init_outgoing_only() {
    let (out_conn, _out_tx, sent_frames) = TestQuicConn::new();
    let out_arc: Arc<dyn OutgoingQuicConnection> = Arc::new(out_conn);
    let channel = ControlChannel::new(Some(out_arc), None);

    let resp = ControlResponse::new(20, ControlResponsePayload::Close(CloseResponsePayload));
    assert!(channel.send_response(resp, None).await.is_ok());
    assert_eq!(get_sent_count(&sent_frames), 1);
}

#[tokio::test]
async fn test_control_channel_dynamic_add_outgoing() {
    let (inc_conn, _, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let (out_conn, _out_tx, sent_frames) = TestQuicConn::new();
    let out_arc: Arc<dyn OutgoingQuicConnection> = Arc::new(out_conn);
    channel.add_outgoing(out_arc);

    let req = ControlRequest::new(
        Some(30),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    assert!(channel.send_request(req).await.is_ok());
    assert_eq!(get_sent_count(&sent_frames), 1);
}

#[tokio::test]
async fn test_control_channel_dynamic_add_incoming() {
    let (out_conn, _, _) = TestQuicConn::new();
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), None);

    let (inc_conn, _inc_tx, sent_frames) = TestQuicConn::new();
    let inc_arc: Arc<dyn IncomingQuicConnection> = Arc::new(inc_conn);
    channel.add_incoming(inc_arc);

    let resp = ControlResponse::new(40, ControlResponsePayload::Close(CloseResponsePayload));
    assert!(channel.send_response(resp, Some(FrameDirection::Incoming)).await.is_ok());
    assert_eq!(get_sent_count(&sent_frames), 1);
}

#[tokio::test]
async fn test_control_channel_stateless_origin_direction() {
    let (out_conn, _, out_sent) = TestQuicConn::new();
    let (inc_conn, _, inc_sent) = TestQuicConn::new();
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), Some(Arc::new(inc_conn)));

    let resp = ControlResponse::new(50, ControlResponsePayload::Close(CloseResponsePayload));
    assert!(channel.send_response(resp, Some(FrameDirection::Outgoing)).await.is_ok());
    assert_eq!(get_sent_count(&out_sent), 1);
    assert_eq!(get_sent_count(&inc_sent), 0);
}

#[tokio::test]
async fn test_control_channel_inactive_direction_fallback() {
    let (out_conn, _, _out_sent) = TestQuicConn::new();
    out_conn.set_should_fail(true);
    let (inc_conn, _, inc_sent) = TestQuicConn::new();

    let channel = ControlChannel::new(Some(Arc::new(out_conn)), Some(Arc::new(inc_conn)));

    let req = ControlRequest::new(
        Some(60),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );

    assert!(channel.send_request(req).await.is_ok());
    assert_eq!(get_sent_count(&inc_sent), 1);
}

#[tokio::test]
async fn test_control_channel_no_direction_available() {
    let channel = ControlChannel::new(None, None);
    let req = ControlRequest::new(
        Some(70),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    assert!(channel.send_request(req).await.is_err());
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_timeout() {
    let (out_conn, _, _) = TestQuicConn::new();
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), None);

    let req = ControlRequest::new(
        Some(80),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
    );

    let result = channel.set_request_and_await_response(req, Duration::from_millis(10)).await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_control_channel_register_and_remove_listeners() {
    let (out_conn, _, _) = TestQuicConn::new();
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), None);

    let _rx = channel.register_response_listener(100);
    channel.remove_response_listener(100);
}

#[tokio::test]
async fn test_control_channel_dispatch_response_to_listener() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let rx = channel.register_response_listener(100);

    let response = ControlResponse::new(
        100,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 1234,
                broadcast_payload: b"test-payload".to_vec(),
            }],
        }),
    );
    let frame = ControlFrame::from(response);

    assert!(inc_tx.send(frame).await.is_ok());

    let res = rx.await;
    assert!(matches!(
        res,
        Ok(ControlResponse {
            sequence_id: 100,
            payload: ControlResponsePayload::Broadcast(ref payload)
        }) if payload.broadcast_info.first().map(|b| b.profile_id) == Some(1234)
            && payload.broadcast_info.first().map(|b| b.broadcast_payload.as_slice())
                == Some(b"test-payload".as_slice())
    ));
}

#[tokio::test]
async fn test_control_channel_remove_listener_prevents_delivery() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let rx = channel.register_response_listener(101);
    channel.remove_response_listener(101);

    let response = ControlResponse::new(
        101,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload { broadcast_info: vec![] }),
    );
    let frame = ControlFrame::from(response);

    assert!(inc_tx.send(frame).await.is_ok());

    assert!(rx.await.is_err());
}

#[tokio::test]
async fn test_control_channel_multiple_concurrent_response_listeners() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let rx1 = channel.register_response_listener(201);
    let rx2 = channel.register_response_listener(202);

    let resp2 = ControlResponse::new(
        202,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 202,
                broadcast_payload: b"payload-2".to_vec(),
            }],
        }),
    );
    let frame2 = ControlFrame::from(resp2);

    let resp1 = ControlResponse::new(
        201,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 201,
                broadcast_payload: b"payload-1".to_vec(),
            }],
        }),
    );
    let frame1 = ControlFrame::from(resp1);

    assert!(inc_tx.send(frame2).await.is_ok());
    assert!(inc_tx.send(frame1).await.is_ok());

    let res1 = rx1.await;
    let res2 = rx2.await;

    assert!(matches!(
        res1,
        Ok(ControlResponse {
            sequence_id: 201,
            payload: ControlResponsePayload::Broadcast(ref p)
        }) if p.broadcast_info.first().map(|b| b.profile_id) == Some(201)
    ));
    assert!(matches!(
        res2,
        Ok(ControlResponse {
            sequence_id: 202,
            payload: ControlResponsePayload::Broadcast(ref p)
        }) if p.broadcast_info.first().map(|b| b.profile_id) == Some(202)
    ));
}

#[tokio::test]
async fn test_control_channel_dispatch_request_to_handler_directions() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let (out_conn, out_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), Some(Arc::new(inc_conn)));

    let mut handler_rx = channel.register_request_handler(ControlRequestType::Broadcast);

    let req_inc = ControlRequest::new(
        Some(301),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 301,
                broadcast_payload: b"inc".to_vec(),
            }],
        }),
    );
    if let Ok(frame_inc) = ControlFrame::try_from(req_inc) {
        assert!(inc_tx.send(frame_inc).await.is_ok());
    }

    let rec1 = handler_rx.recv().await;
    assert!(matches!(
        rec1,
        Some((
            ControlRequest {
                sequence_id: 301,
                payload: ControlRequestPayload::Broadcast(ref request)
            },
            FrameDirection::Incoming
        )) if request.broadcast_info.first().map(|b| b.profile_id) == Some(301)
    ));

    let req_out = ControlRequest::new(
        Some(302),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 302,
                broadcast_payload: b"out".to_vec(),
            }],
        }),
    );
    if let Ok(frame_out) = ControlFrame::try_from(req_out) {
        assert!(out_tx.send(frame_out).await.is_ok());
    }

    let rec2 = handler_rx.recv().await;
    assert!(matches!(
        rec2,
        Some((ControlRequest { sequence_id: 302, .. }, FrameDirection::Outgoing))
    ));
}

#[tokio::test]
async fn test_control_channel_multiple_request_handlers_demux() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let mut broadcast_rx = channel.register_request_handler(ControlRequestType::Broadcast);
    let mut close_rx = channel.register_request_handler(ControlRequestType::Close);

    let close_req = ControlRequest::new(
        Some(401),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: b"12345678".to_vec() }),
    );
    if let Ok(close_frame) = ControlFrame::try_from(close_req) {
        assert!(inc_tx.send(close_frame).await.is_ok());
    }

    let rec_close = close_rx.recv().await;
    assert!(matches!(
        rec_close,
        Some((
            ControlRequest {
                sequence_id: 401,
                payload: ControlRequestPayload::Close(ref request)
            },
            _
        )) if request.connection_id == b"12345678"
    ));

    assert!(broadcast_rx.try_recv().is_err());
}

#[tokio::test]
async fn test_control_channel_unhandled_frames_do_not_block() {
    let (inc_conn, inc_tx, _) = TestQuicConn::new();
    let channel = ControlChannel::new(None, Some(Arc::new(inc_conn)));

    let resp = ControlResponse::new(
        999,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload { broadcast_info: vec![] }),
    );
    let resp_frame = ControlFrame::from(resp);
    assert!(inc_tx.send(resp_frame).await.is_ok());

    let req = ControlRequest::new(
        Some(998),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    if let Ok(req_frame) = ControlFrame::try_from(req) {
        assert!(inc_tx.send(req_frame).await.is_ok());
    }

    let mut broadcast_rx = channel.register_request_handler(ControlRequestType::Broadcast);
    let broadcast_req = ControlRequest::new(
        Some(1000),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
    );
    if let Ok(broadcast_frame) = ControlFrame::try_from(broadcast_req) {
        assert!(inc_tx.send(broadcast_frame).await.is_ok());
    }

    let received = broadcast_rx.recv().await;
    assert!(matches!(received, Some((ControlRequest { sequence_id: 1000, .. }, _))));
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_success() {
    let (out_conn, out_tx, sent_frames) = TestQuicConn::new();
    let channel = Arc::new(ControlChannel::new(Some(Arc::new(out_conn)), None));

    let channel_clone = channel.clone();
    let request_handle = tokio::spawn(async move {
        let req = ControlRequest::new(
            Some(500),
            ControlRequestPayload::Broadcast(BroadcastRequestPayload {
                broadcast_info: vec![BroadcastInfoPayload {
                    profile_id: 500,
                    broadcast_payload: b"resp-data".to_vec(),
                }],
            }),
        );
        channel_clone.set_request_and_await_response(req, Duration::from_secs(2)).await
    });

    while get_sent_count(&sent_frames) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let response = ControlResponse::new(
        500,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload {
            broadcast_info: vec![BroadcastInfoPayload {
                profile_id: 500,
                broadcast_payload: b"resp-data".to_vec(),
            }],
        }),
    );
    let resp_frame = ControlFrame::from(response);
    assert!(out_tx.send(resp_frame).await.is_ok());

    let join_res = request_handle.await;
    assert!(join_res.is_ok());
    if let Ok(result) = join_res {
        assert!(matches!(
            result,
            Ok(ControlResponse {
                sequence_id: 500,
                payload: ControlResponsePayload::Broadcast(ref resp)
            }) if resp.broadcast_info.first().map(|b| b.profile_id) == Some(500)
                && resp.broadcast_info.first().map(|b| b.broadcast_payload.as_slice())
                    == Some(b"resp-data".as_slice())
        ));
    }
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_auto_seq_id() {
    let (out_conn, out_tx, sent_frames) = TestQuicConn::new();
    let channel = Arc::new(ControlChannel::new(Some(Arc::new(out_conn)), None));

    let channel_clone = channel.clone();
    let request_handle = tokio::spawn(async move {
        let req = ControlRequest::new(
            None,
            ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
        );
        channel_clone.set_request_and_await_response(req, Duration::from_secs(2)).await
    });

    while get_sent_count(&sent_frames) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
    #[allow(clippy::unwrap_used)]
    let sent_seq_id = sent_frames.lock().unwrap().first().map(|f| f.sequence_id()).unwrap_or(0);
    assert_ne!(sent_seq_id, 0);

    let response = ControlResponse::new(
        sent_seq_id,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload { broadcast_info: vec![] }),
    );
    let resp_frame = ControlFrame::from(response);
    assert!(out_tx.send(resp_frame).await.is_ok());

    let join_res = request_handle.await;
    assert!(join_res.is_ok());
    if let Ok(result) = join_res {
        assert!(result.is_ok());
    }
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_peer_error() {
    let (out_conn, out_tx, sent_frames) = TestQuicConn::new();
    let channel = Arc::new(ControlChannel::new(Some(Arc::new(out_conn)), None));

    let channel_clone = channel.clone();
    let request_handle = tokio::spawn(async move {
        let req = ControlRequest::new(
            Some(600),
            ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
        );
        channel_clone.set_request_and_await_response(req, Duration::from_secs(2)).await
    });

    while get_sent_count(&sent_frames) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let response = ControlResponse::new(
        600,
        ControlResponsePayload::Error(ErrorResponsePayload { error_code: ErrorCode::NotAllowed }),
    );
    let resp_frame = ControlFrame::from(response);
    assert!(out_tx.send(resp_frame).await.is_ok());

    let join_res = request_handle.await;
    assert!(join_res.is_ok());
    if let Ok(result) = join_res {
        assert!(
            matches!(result, Err(TransportError::InternalError(msg)) if msg.contains("NotAllowed"))
        );
    }
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_type_mismatch() {
    let (out_conn, out_tx, sent_frames) = TestQuicConn::new();
    let channel = Arc::new(ControlChannel::new(Some(Arc::new(out_conn)), None));

    let channel_clone = channel.clone();
    let request_handle = tokio::spawn(async move {
        let req = ControlRequest::new(
            Some(700),
            ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
        );
        channel_clone.set_request_and_await_response(req, Duration::from_secs(2)).await
    });

    while get_sent_count(&sent_frames) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let response = ControlResponse::new(700, ControlResponsePayload::Close(CloseResponsePayload));
    let resp_frame = ControlFrame::from(response);
    assert!(out_tx.send(resp_frame).await.is_ok());

    let join_res = request_handle.await;
    assert!(join_res.is_ok());
    if let Ok(result) = join_res {
        assert!(
            matches!(result, Err(TransportError::InternalError(msg)) if msg.contains("unexpected response type"))
        );
    }
}

#[tokio::test]
async fn test_control_channel_set_request_and_await_response_send_failure_cleans_up() {
    let (out_conn, _, _) = TestQuicConn::new();
    out_conn.set_should_fail(true);
    let channel = ControlChannel::new(Some(Arc::new(out_conn)), None);

    let req = ControlRequest::new(
        Some(800),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
    );

    let result = channel.set_request_and_await_response(req, Duration::from_secs(2)).await;

    assert!(matches!(result, Err(TransportError::ConnectionBroken(_))));
}

#[tokio::test]
async fn test_control_channel_connection_eviction_on_send_failure() {
    let (out_conn, _, out_sent) = TestQuicConn::new();
    out_conn.set_should_fail(true);
    let (inc_conn, _, inc_sent) = TestQuicConn::new();

    let channel = ControlChannel::new(Some(Arc::new(out_conn)), Some(Arc::new(inc_conn)));

    let req1 = ControlRequest::new(
        Some(901),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    assert!(channel.send_request(req1).await.is_ok());
    assert_eq!(get_sent_count(&out_sent), 0);
    assert_eq!(get_sent_count(&inc_sent), 1);

    let req2 = ControlRequest::new(
        Some(902),
        ControlRequestPayload::Close(CloseRequestPayload { connection_id: vec![] }),
    );
    assert!(channel.send_request(req2).await.is_ok());
    assert_eq!(get_sent_count(&inc_sent), 2);
}

#[tokio::test]
async fn test_format_control_frame() {
    let req = ControlRequest::new(
        Some(10),
        ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info: vec![] }),
    );
    if let Ok(req_frame) = ControlFrame::try_from(req) {
        assert!(format_control_frame(&req_frame).starts_with("Request("));
    }

    let resp = ControlResponse::new(
        10,
        ControlResponsePayload::Broadcast(BroadcastResponsePayload { broadcast_info: vec![] }),
    );
    let resp_frame = ControlFrame::from(resp);
    assert!(format_control_frame(&resp_frame).starts_with("Response("));

    let mut raw_frame = ControlFrame::new();
    raw_frame.set_sequence_id(99);
    assert_eq!(format_control_frame(&raw_frame), "ControlFrame(seq_id=99)");
}
