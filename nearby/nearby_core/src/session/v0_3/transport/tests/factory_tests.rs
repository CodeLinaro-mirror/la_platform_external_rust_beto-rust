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

use crate::medium::{Network, ServerSocket};
use crate::service_registration::ActiveServiceConfig;
use crate::session::v0_3::data_link::{
    MediumMigrationInitiator, MediumMigrationResponder, PathNegotiationInitiator,
    PathNegotiationResponder,
};
use crate::session::v0_3::transport::factory::TransportFactoryImpl;
use crate::session::v0_3::transport::quic_connection::FakeQuicConnection;
use crate::session::v0_3::transport::{
    AuthContext, BroadcastInfo, BroadcastRequester, BroadcastResponder, ClientPeerTransport,
    ComposedQuicConnection, HttpRequestSender, IncomingQuicConnection, OutgoingQuicConnection,
    QuicConnectionFactory, ServerPeerTransport, ServerSocketId, TransportError, TransportFactory,
};
use async_trait::async_trait;
use identity_codec::api::{
    Codec, ConnectivityConfig, DecodedDeviceInfo, DecodingResult, FixedIdentityHash,
};
use identity_codec::types::DeviceUniqueId;
use identity_manager::types::{
    BackgroundVisibilityChangedReceiver, BroadcastSessionId, DiscoveryCredentialsChangesReceiver,
    IdentityHandle, StableDeviceId,
};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use unified_protocol_common::{DeviceName, DeviceType, ServiceId, VisibilityScope};

struct DummyRequestSender;
#[async_trait]
impl HttpRequestSender for DummyRequestSender {
    async fn send_request(
        &self,
        _request: http3::HttpRequest,
    ) -> Result<http3::HttpResponse, http3::Http3Error> {
        unimplemented!()
    }
}

struct FakeCodec {
    decoding_result:
        Mutex<Option<Result<DecodingResult, identity_codec::errors::DecodingWithVisibilityError>>>,
}

impl FakeCodec {
    fn new(
        result: Result<DecodingResult, identity_codec::errors::DecodingWithVisibilityError>,
    ) -> Self {
        Self { decoding_result: Mutex::new(Some(result)) }
    }
}

#[async_trait]
impl Codec for FakeCodec {
    fn encode(
        &self,
        _sections: HashMap<
            identity_codec::api::CredentialScope,
            identity_codec::api::SectionEncoding,
        >,
        _short_format: bool,
        _connectivity_config: ConnectivityConfig,
    ) -> Result<
        identity_codec::api::AdvertisementServiceData,
        identity_codec::errors::EncodingWithVisibilityError,
    > {
        unimplemented!()
    }

    fn decode(
        &self,
        _data: &[u8],
    ) -> Result<DecodingResult, identity_codec::errors::DecodingWithVisibilityError> {
        let Ok(mut guard) = self.decoding_result.lock() else {
            return Err(
                identity_codec::errors::DecodingWithVisibilityError::MetadataDecryptionFailed,
            );
        };
        guard.take().unwrap_or(Err(
            identity_codec::errors::DecodingWithVisibilityError::MetadataDecryptionFailed,
        ))
    }

    fn encode_wakeup(
        &self,
        _visibility_scope: VisibilityScope,
        _service_id: ServiceId,
    ) -> Result<
        Vec<identity_codec::api::AdvertisementServiceData>,
        identity_codec::errors::EncodingWithVisibilityError,
    > {
        unimplemented!()
    }

    fn is_decoded_device_valid(&self, _identity_handle: IdentityHandle) -> bool {
        unimplemented!()
    }

    fn is_the_same_device(
        &self,
        _stable_id: StableDeviceId,
        _broadcast_session_id: BroadcastSessionId,
    ) -> bool {
        unimplemented!()
    }

    async fn broadcast_credentials_changed(
        &self,
    ) -> Result<VisibilityScope, identity_manager::errors::IdentityManagerError> {
        unimplemented!()
    }

    fn subscribe_to_discovery_credentials_changes(&self) -> DiscoveryCredentialsChangesReceiver {
        unimplemented!()
    }

    fn subscribe_to_background_visibility_changes(&self) -> BackgroundVisibilityChangedReceiver {
        unimplemented!()
    }

    fn rotate_broadcast_session_id(&self) {
        unimplemented!()
    }

    fn local_broadcast_session_id(&self) -> BroadcastSessionId {
        unimplemented!()
    }

    fn set_active_service_ids(&self, _active_service_ids: HashSet<ServiceId>) {}

    fn get_fixed_identity_hashes(
        &self,
        _services: Vec<ServiceId>,
        _sequence_numbers: Vec<u64>,
    ) -> Vec<FixedIdentityHash> {
        unimplemented!()
    }

    fn encode_oob_payload(
        &self,
    ) -> Result<(String, IdentityHandle), identity_codec::errors::EncodingWithVisibilityError> {
        unimplemented!()
    }

    fn decode_oob_payload(
        &self,
        _payload: &str,
    ) -> Result<IdentityHandle, identity_codec::errors::DecodingWithVisibilityError> {
        unimplemented!()
    }

    fn encode_migration_session_id(
        &self,
        _session_id: [u8; 7],
    ) -> Result<
        identity_codec::api::AdvertisementServiceData,
        identity_codec::errors::EncodingWithVisibilityError,
    > {
        unimplemented!()
    }
}

struct FakeBroadcastRequester {
    broadcasts: Mutex<Option<Result<Vec<BroadcastInfo>, std::io::Error>>>,
}

impl FakeBroadcastRequester {
    fn new(result: Result<Vec<BroadcastInfo>, std::io::Error>) -> Self {
        Self { broadcasts: Mutex::new(Some(result)) }
    }
}

#[async_trait]
impl BroadcastRequester for FakeBroadcastRequester {
    async fn request_broadcasts(
        &self,
        _broadcast_info: Vec<BroadcastInfo>,
    ) -> Result<Vec<BroadcastInfo>, std::io::Error> {
        let Ok(mut guard) = self.broadcasts.lock() else {
            return Err(std::io::Error::other("Lock poisoned"));
        };
        guard.take().unwrap_or_else(|| Err(std::io::Error::other("No broadcasts")))
    }
}

struct FakeQuicConnectionFactory {
    rx: Mutex<Option<mpsc::Receiver<Box<dyn IncomingQuicConnection>>>>,
}

impl FakeQuicConnectionFactory {
    fn new(rx: mpsc::Receiver<Box<dyn IncomingQuicConnection>>) -> Self {
        Self { rx: Mutex::new(Some(rx)) }
    }
}

#[async_trait]
impl QuicConnectionFactory for FakeQuicConnectionFactory {
    async fn try_connect(
        &self,
        _server_addr: SocketAddr,
        _network: Option<Arc<dyn Network>>,
        _identity_handle: Option<IdentityHandle>,
    ) -> Result<Box<dyn OutgoingQuicConnection>, TransportError> {
        unimplemented!()
    }

    fn listen_to_server_socket(
        &self,
        _server_socket: ServerSocket,
    ) -> mpsc::Receiver<Box<dyn IncomingQuicConnection>> {
        let (tx, mut rx) = mpsc::channel(1);
        if let Ok(mut guard) = self.rx.lock() {
            if let Some(receiver) = guard.take() {
                return receiver;
            }
        }
        rx
    }
}

#[tokio::test]
async fn test_factory_get_transports() {
    let codec = Arc::new(FakeCodec::new(Err(
        identity_codec::errors::DecodingWithVisibilityError::MetadataDecryptionFailed,
    )));
    let (_active_tx, active_rx) = watch::channel(HashMap::new());
    let (conn_tx, conn_rx) = mpsc::channel(1);
    let qcf = Arc::new(FakeQuicConnectionFactory::new(conn_rx));

    let transport_factory = TransportFactoryImpl::new(codec, active_rx, qcf);

    let sender = Arc::new(DummyRequestSender);
    let (_req_tx, req_rx) = mpsc::channel(1);

    let _client_transport = transport_factory.get_client_peer_transport(sender);
    let _server_transport = transport_factory.get_server_peer_transport(req_rx);
}

#[tokio::test]
async fn test_factory_take_incoming_peer_connection_receiver() {
    let codec = Arc::new(FakeCodec::new(Err(
        identity_codec::errors::DecodingWithVisibilityError::MetadataDecryptionFailed,
    )));
    let (_active_tx, active_rx) = watch::channel(HashMap::new());
    let (conn_tx, conn_rx) = mpsc::channel(1);
    let qcf = Arc::new(FakeQuicConnectionFactory::new(conn_rx));

    let mut transport_factory = TransportFactoryImpl::new(codec, active_rx, qcf);

    let rx1 = transport_factory.take_incoming_peer_connection_receiver();
    assert!(rx1.is_some());

    let rx2 = transport_factory.take_incoming_peer_connection_receiver();
    assert!(rx2.is_none());
}

#[tokio::test]
#[ignore]
// TODO: Implement BroadcastRequester and re-enable this test
async fn test_setup_transport_server_success() {
    // 1. Setup mock/fake decoded result
    let test_stable_id = StableDeviceId::new([1; 16]);
    let device_id = DeviceUniqueId::Stable(test_stable_id);
    let decoded_info = DecodedDeviceInfo {
        device_name: DeviceName::new("decoded-test-device".to_string(), false),
        device_image_url: None,
        device_type: DeviceType::default(),
    };
    let decode_ok = DecodingResult::Decoded {
        device_unique_id: device_id,
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: decoded_info,
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let codec = Arc::new(FakeCodec::new(Ok(decode_ok)));
    let (_active_tx, active_rx) = watch::channel(HashMap::new());

    // 2. Setup fake connection to yield when the transport factory polls
    let (conn_tx, conn_rx) = mpsc::channel(1);
    let qcf = Arc::new(FakeQuicConnectionFactory::new(conn_rx));

    let mut transport_factory = TransportFactoryImpl::new(codec, active_rx, qcf);
    let mut peer_rx_opt = transport_factory.take_incoming_peer_connection_receiver();
    assert!(peer_rx_opt.is_some());
    let Some(mut peer_rx) = peer_rx_opt else {
        return;
    };

    // Start setup_transport_server
    let (_server_socket_tx, server_socket_rx) = mpsc::channel(1);
    let server_socket = ServerSocket::Custom(server_socket_rx);
    let setup_res = transport_factory.setup_transport_server(42, server_socket).await;
    assert!(setup_res.is_ok());

    // Prepare broadcast requester response
    let fake_broadcast_info =
        BroadcastInfo { profile_id: 100, broadcast_payload: b"mock-payload".to_vec() };
    let requester = Arc::new(FakeBroadcastRequester::new(Ok(vec![fake_broadcast_info])));

    let quic_conn = Box::new(FakeQuicConnection::new());

    let send_res = conn_tx.send(quic_conn).await;
    assert!(send_res.is_ok());

    // Receive incoming peer connection and verify fields
    let incoming_peer = peer_rx.recv().await;
    assert!(incoming_peer.is_some());
    let Some(peer) = incoming_peer else {
        return;
    };

    assert_eq!(peer.server_socket_id, 42);
    assert_eq!(peer.device_info.name().raw_device_name(), "decoded-test-device");
    assert!(!peer.device_info.name().is_truncated());
}

#[tokio::test]
#[ignore]
// TODO: Implement BroadcastRequester and re-enable this test
async fn test_setup_transport_server_empty_broadcast_ignored() {
    let codec = Arc::new(FakeCodec::new(Err(
        identity_codec::errors::DecodingWithVisibilityError::MetadataDecryptionFailed,
    )));
    let (_active_tx, active_rx) = watch::channel(HashMap::new());
    let (conn_tx, conn_rx) = mpsc::channel(1);
    let qcf = Arc::new(FakeQuicConnectionFactory::new(conn_rx));

    let mut transport_factory = TransportFactoryImpl::new(codec, active_rx, qcf);
    let mut peer_rx_opt = transport_factory.take_incoming_peer_connection_receiver();
    assert!(peer_rx_opt.is_some());
    let Some(mut peer_rx) = peer_rx_opt else {
        return;
    };

    let (_server_socket_tx, server_socket_rx) = mpsc::channel(1);
    let server_socket = ServerSocket::Custom(server_socket_rx);
    let setup_res = transport_factory.setup_transport_server(42, server_socket).await;
    assert!(setup_res.is_ok());

    // Prepare broadcast requester empty response
    let requester = Arc::new(FakeBroadcastRequester::new(Ok(vec![])));

    let quic_conn = Box::new(FakeQuicConnection::new());

    let send_res = conn_tx.send(quic_conn).await;
    assert!(send_res.is_ok());

    // Verify no incoming peer connection is yielded
    tokio::select! {
        _ = peer_rx.recv() => panic!("Empty broadcasts should be ignored"),
        _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
    }
}
