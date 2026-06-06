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

use crate::connection::endpoint::protocol::up::protocol::UpCommunicationProtocolImpl;
use crate::connection::endpoint::protocol::{
    ClientConnectionMethod, CommunicationProtocolImpl, IncomingTransferEvent,
    ProtocolAuthenticationResult, ServerInfo,
};
use crate::medium::{MediumReader, MediumWriter, PhysicalSocket, ServerSocket};
use crate::{
    DiscoveryProtocol, FilePayload, IncomingPayloadType, IncomingTransferState,
    OutgoingTransferState, Payload, PayloadContent, PayloadId,
};
use async_trait::async_trait;
use common::data_elements::ServiceId;
use crypto_provider_rustcrypto::RustCrypto;
use identity_codec::api::Codec;
use identity_codec::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use identity_codec::types::{
    AdvertisementServiceData, ContentTypeHint, DecodedResult, EncodingRequest,
};
use identity_manager::errors::IdentityManagerError;
use identity_manager::types::{
    BroadcastSessionId, IdentityHandle, StableDeviceId, BROADCAST_SESSION_ID_SIZE,
};
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::tempdir;
use tokio::sync::{mpsc, Mutex};
use unified_protocol_common::VisibilityScope;

// Mock Codec
struct MockCodec {
    broadcast_session_id: std::sync::Mutex<BroadcastSessionId>,
}

impl MockCodec {
    pub(super) fn new() -> Self {
        Self {
            broadcast_session_id: std::sync::Mutex::new(BroadcastSessionId::new(rand::random::<
                [u8; BROADCAST_SESSION_ID_SIZE],
            >())),
        }
    }
}

#[async_trait]
impl Codec for MockCodec {
    fn encode_with_visibility(
        &self,
        _encoding_request: &EncodingRequest,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        unimplemented!()
    }

    fn decode_with_visibility(
        &self,
        _data: &[u8],
        _content_type_hint: ContentTypeHint,
    ) -> Result<DecodedResult, DecodingWithVisibilityError> {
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

    async fn broadcast_credentials_changed(&self) -> Result<VisibilityScope, IdentityManagerError> {
        unimplemented!()
    }

    async fn discovery_credentials_changed(&self) -> Result<(), IdentityManagerError> {
        unimplemented!()
    }

    fn rotate_broadcast_session_id(&self) {
        let mut broadcast_session_id = self.broadcast_session_id.lock().unwrap();
        let new_id = rand::random::<[u8; BROADCAST_SESSION_ID_SIZE]>();
        *broadcast_session_id = BroadcastSessionId::new(new_id);
    }

    fn local_broadcast_session_id(&self) -> BroadcastSessionId {
        *self.broadcast_session_id.lock().unwrap()
    }
}

#[cfg(unix)]
use std::os::unix::io::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;

#[tokio::test]
#[allow(clippy::panic)]
async fn test_up_protocol_multiplexing_and_file_transfer() {
    let _ = env_logger::builder().is_test(true).try_init();

    // Setup Server
    let temp_dir = tempdir().unwrap();
    let received_files_path = temp_dir.path().to_path_buf();

    let server_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
        Arc::new(MockCodec::new()),
        received_files_path.clone(),
    );

    let server_socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let server_addr = server_socket.local_addr().unwrap();
    let mut server = server_proto
        .setup_server_through_socket(ServerSocket::Udp(Arc::new(server_socket)))
        .await
        .expect("Failed to setup server");
    let mut incoming_connections =
        server.incoming_connections().expect("Failed to get incoming connections");

    // Setup Client
    let client_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
        Arc::new(MockCodec::new()),
        PathBuf::from("/tmp"), // Client doesn't receive files in this test
    );

    // Test 1: Connect and verify default service (Dtdi/1)
    let (mut client_service_conn, _) = client_proto
        .connect(
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
                server_socket_addr: server_addr,
                local_ip_addr: None,
            }),
            None,
            None,
        )
        .await
        .expect("Failed to connect");

    // Wait for server to accept connection
    // We expect the server to report a new incoming connection for Dtdi (ServiceId 1)
    let incoming = incoming_connections.recv().await;
    assert!(incoming.is_some());
    let (_, mut server_service_conn, _) = incoming.unwrap();

    let DiscoveryProtocol::Presence { service_id } = server_service_conn.discovery_protocol();
    assert_eq!(service_id, &ServiceId::from(1));

    // Test 2: Data Transfer (Bytes) on Dtdi
    let payload_id = PayloadId(12345);
    let payload_content = vec![1, 2, 3, 4, 5];
    let payload = Payload::new(payload_id, PayloadContent::Bytes(payload_content.clone()), false);

    client_service_conn.send(payload);

    // Verify receipt
    let mut rx = server_service_conn.on_incoming_transfer_event().unwrap();
    // Expect TransferStart
    match rx.recv().await.unwrap() {
        IncomingTransferEvent::TransferStart(id, IncomingPayloadType::Bytes { .. }) => {
            assert_eq!(id, payload_id);
        }
        _ => panic!("Expected TransferStart"),
    }
    // Expect TransferEvent (PayloadReceived)
    match rx.recv().await.unwrap() {
        IncomingTransferEvent::TransferEvent(
            id,
            IncomingTransferState::PayloadReceived { payload },
        ) => {
            assert_eq!(id, payload_id);
            if let PayloadContent::Bytes(data) = payload.content() {
                assert_eq!(*data, payload_content);
            } else {
                panic!("Expected Bytes content");
            }
        }
        _ => panic!("Expected PayloadReceived"),
    }

    // Test 3: Multiplexing - New Service (QuickShare/9)
    let _qs_service_id = ServiceId::from(9).0;

    // Create a client-side handle for the *same* physical connection but different service
    // Note: UpCommunicationProtocolImpl::connect should reuse the existing connection from the pool.
    let (mut client_qs_conn, _) = client_proto
        .connect(
            DiscoveryProtocol::Presence { service_id: ServiceId::from(9) },
            ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
                server_socket_addr: server_addr,
                local_ip_addr: None,
            }),
            None,
            None,
        )
        .await
        .expect("Failed to connect QS");

    let mut qs_events = client_qs_conn.outgoing_transfer_events();
    // Send data on QS service to trigger server-side creation
    let qs_payload_id = PayloadId(67890);
    let qs_payload = Payload::new(qs_payload_id, PayloadContent::Bytes(vec![9, 9, 9]), false);
    client_qs_conn.send(qs_payload);

    // Wait for client to complete send
    loop {
        match qs_events.recv().await {
            Ok((id, state)) if id == qs_payload_id => match state {
                OutgoingTransferState::TransferComplete => break,
                OutgoingTransferState::TransferFailed => panic!("Failed to send QS payload"),
                _ => {}
            },
            _ => {}
        }
    }

    // Verify server receives new incoming connection for QuickShare
    let incoming_qs = incoming_connections.recv().await;
    assert!(incoming_qs.is_some(), "Server closed incoming connections unexpectedly");
    let (_, mut server_qs_conn, _) = incoming_qs.unwrap();

    let DiscoveryProtocol::Presence { service_id } = server_qs_conn.discovery_protocol();
    assert_eq!(service_id, &ServiceId::from(9), "Unexpected service ID: {service_id:?}");

    // Verify receipt on QS service
    let mut rx_qs = server_qs_conn.on_incoming_transfer_event().unwrap();
    match rx_qs.recv().await.unwrap() {
        IncomingTransferEvent::TransferStart(id, ..) => assert_eq!(id, qs_payload_id),
        _ => panic!("Expected TransferStart QS"),
    }
    match rx_qs.recv().await.unwrap() {
        IncomingTransferEvent::TransferEvent(id, IncomingTransferState::PayloadReceived { .. }) => {
            assert_eq!(id, qs_payload_id)
        }
        _ => panic!("Expected PayloadReceived QS"),
    }

    // Test 4: File Transfer
    let file_payload_id = PayloadId(55555);
    let file_name = "test_file.txt";
    let file_content = b"Hello File World";

    // Create source file
    let source_dir = tempdir().unwrap();
    let source_file_path = source_dir.path().join(file_name);
    let fd_file; // Keep file open for FD
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&source_file_path).unwrap();
        f.write_all(file_content).unwrap();
        f.flush().unwrap();
        fd_file = std::fs::File::open(&source_file_path).unwrap();
    }

    let file_payload_obj = FilePayload::FromFd {
        #[cfg(unix)]
        fd: fd_file.as_raw_fd(),
        #[cfg(windows)]
        fd: fd_file.as_raw_handle() as i32,
        size: file_content.len(),
        file_name: file_name.to_string(),
        parent_folder: None,
    };
    let payload = Payload::new(file_payload_id, PayloadContent::File(file_payload_obj), false);

    // Send file on Dtdi connection
    let mut file_tx_events = client_service_conn.outgoing_transfer_events();
    client_service_conn.send(payload);

    // Wait for client to complete send
    loop {
        match file_tx_events.recv().await {
            Ok((id, state)) if id == file_payload_id => match state {
                OutgoingTransferState::TransferComplete => break,
                OutgoingTransferState::TransferFailed => panic!("File transfer failed"),
                _ => {}
            },
            _ => {}
        }
    }

    // Verify receipt on server (Dtdi)
    // We reuse rx from Dtdi
    // Expect TransferStart
    match rx.recv().await.unwrap() {
        IncomingTransferEvent::TransferStart(id, IncomingPayloadType::File { .. }) => {
            assert_eq!(id, file_payload_id);
        }
        _ => panic!("Expected TransferStart File"),
    }

    // Expect Transferring (Progress) events - might be multiple or zero depending on size/speed
    loop {
        match rx.recv().await.unwrap() {
            IncomingTransferEvent::TransferEvent(
                id,
                IncomingTransferState::Transferring { .. },
            ) => {
                assert_eq!(id, file_payload_id);
                // Continue waiting for complete
            }
            IncomingTransferEvent::TransferEvent(
                id,
                IncomingTransferState::PayloadReceived { .. },
            ) => {
                assert_eq!(id, file_payload_id);
                break;
            }
            _ => panic!("Unexpected event during file transfer"),
        }
    }

    // Verify file content on disk.
    let dest_path = received_files_path.join(file_name);
    assert!(dest_path.exists());
    let dest_content = tokio::fs::read(dest_path).await.unwrap();
    assert_eq!(dest_content, file_content);
}

use crate::medium::ConnectionMedium;
use tokio::io::DuplexStream;

struct FakePhysicalSocket {
    reader: MediumReader,
    writer: MediumWriter,
}

impl FakePhysicalSocket {
    fn new(stream: DuplexStream) -> Self {
        let (reader, writer) = tokio::io::split(stream);
        Self {
            reader: MediumReader(Arc::new(Mutex::new(Box::new(reader)))),
            writer: MediumWriter(Arc::new(Mutex::new(Box::new(writer)))),
        }
    }
}

#[async_trait]
impl PhysicalSocket for FakePhysicalSocket {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }

    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }

    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}

#[tokio::test]
#[allow(clippy::panic)]
async fn test_up_protocol_socket_connection() {
    let _ = env_logger::builder().is_test(true).try_init();

    // Create a duplex stream to simulate the socket connection
    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let (client_reader, client_writer) = tokio::io::split(client_rw);

    let client_medium_reader = MediumReader(Arc::new(Mutex::new(Box::new(client_reader))));
    let client_medium_writer = MediumWriter(Arc::new(Mutex::new(Box::new(client_writer))));

    // Setup Server
    let _temp_dir = tempdir().unwrap();
    let received_files_path = _temp_dir.path().to_path_buf();
    let server_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
        Arc::new(MockCodec::new()),
        received_files_path.clone(),
    );

    let (socket_tx, socket_rx) = mpsc::channel(1);
    let mut server = server_proto
        .setup_server_through_socket(ServerSocket::Custom(socket_rx))
        .await
        .expect("Failed to setup server");
    let mut incoming_connections =
        server.incoming_connections().expect("Failed to get incoming connections");

    // Simulate incoming connection on server side
    let server_socket = Box::new(FakePhysicalSocket::new(server_rw));
    // We need to cast to Box<dyn PhysicalSocket>
    let _ = socket_tx.send(server_socket).await;

    // Setup Client
    let client_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
        Arc::new(MockCodec::new()),
        PathBuf::from("/tmp"),
    );

    // Client Connect
    let (mut client_service_conn, auth_result) = client_proto
        .connect(
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            ClientConnectionMethod::Socket {
                reader: client_medium_reader,
                writer: client_medium_writer,
            },
            None,
            None,
        )
        .await
        .expect("Failed to connect");
    let client_pin_code = match auth_result {
        ProtocolAuthenticationResult::Unconfirmed { pin_code, .. } => pin_code,
        _ => panic!("Expect unconfirmed authentication result in client side"),
    };

    // Send Data from Client
    let payload_id = PayloadId(999);
    let payload_content = vec![0xAA, 0xBB];
    let payload = Payload::new(payload_id, PayloadContent::Bytes(payload_content.clone()), false);

    let mut outgoing_events = client_service_conn.outgoing_transfer_events();
    client_service_conn.send(payload);

    // Wait for client to complete send
    loop {
        match outgoing_events.recv().await {
            Ok((id, state)) if id == payload_id => match state {
                OutgoingTransferState::TransferComplete => break,
                OutgoingTransferState::TransferFailed => panic!("Failed to send payload"),
                _ => {}
            },
            _ => {}
        }
    }

    // Verify on Server
    // We expect the server to report a new incoming connection for Dtdi (ServiceId 1)
    let incoming = incoming_connections.recv().await;
    assert!(incoming.is_some());
    let (_, mut server_service_conn, auth_result) = incoming.unwrap();
    let server_pin_code = match auth_result {
        ProtocolAuthenticationResult::Unconfirmed { pin_code, .. } => pin_code,
        _ => panic!("Expect unconfirmed authentication result in server side"),
    };
    assert_eq!(client_pin_code, server_pin_code, "client side pin code {client_pin_code} is not same as server side pin code {server_pin_code}");

    let DiscoveryProtocol::Presence { service_id } = server_service_conn.discovery_protocol();
    assert_eq!(service_id, &ServiceId::from(1));

    // Verify data receipt
    let mut rx = server_service_conn.on_incoming_transfer_event().unwrap();
    match rx.recv().await.unwrap() {
        IncomingTransferEvent::TransferStart(id, IncomingPayloadType::Bytes { .. }) => {
            assert_eq!(id, payload_id);
        }
        _ => panic!("Expected TransferStart"),
    }
    match rx.recv().await.unwrap() {
        IncomingTransferEvent::TransferEvent(
            id,
            IncomingTransferState::PayloadReceived { payload },
        ) => {
            assert_eq!(id, payload_id);
            if let PayloadContent::Bytes(data) = payload.content() {
                assert_eq!(*data, payload_content);
            } else {
                panic!("Expected Bytes content");
            }
        }
        _ => panic!("Expected PayloadReceived"),
    }
}

#[tokio::test]
#[allow(clippy::panic)]
async fn test_up_protocol_migration_ble_to_wifi() {
    tokio::time::timeout(std::time::Duration::from_secs(180), async {
        let _ = env_logger::builder().is_test(true).try_init();

        // 1. Setup Server Protocol (Shared State)
        let temp_dir = tempdir().unwrap();
        let received_files_path = temp_dir.path().to_path_buf();
        let server_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
            Arc::new(MockCodec::new()),
            received_files_path.clone(),
        );

        // 2. Start Server 1 (Custom Socket)
        let (socket_tx, socket_rx) = mpsc::channel(1);
        let mut server1 = server_proto
            .setup_server_through_socket(ServerSocket::Custom(socket_rx))
            .await
            .expect("Failed to setup server 1");
        let mut incoming_connections1 =
            server1.incoming_connections().expect("Failed to get incoming connections 1");

        // 3. Setup Client
        let client_proto = UpCommunicationProtocolImpl::<RustCrypto>::new(
            Arc::new(MockCodec::new()),
            PathBuf::from("/tmp"),
        );

        // 4. Connect Client (Initial Link - Custom)
        let (client_rw, server_rw) = tokio::io::duplex(4096);
        let (client_reader, client_writer) = tokio::io::split(client_rw);

        // Feed server side of custom link, simulate BLE L2CAP
        let server_socket_fake = Box::new(FakePhysicalSocket::new(server_rw));
        let _ = socket_tx.send(server_socket_fake).await;

        let (mut client_service_conn, _) = client_proto
            .connect(
                DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
                ClientConnectionMethod::Socket {
                    reader: MediumReader(Arc::new(Mutex::new(Box::new(client_reader)))),
                    writer: MediumWriter(Arc::new(Mutex::new(Box::new(client_writer)))),
                },
                None,
                None,
            )
            .await
            .expect("Failed to connect initial link");

        // 5. Send Data A (Custom Link)
        let payload_id_a = PayloadId(111);
        let payload_content_a = vec![0xAA];
        let payload_a =
            Payload::new(payload_id_a, PayloadContent::Bytes(payload_content_a.clone()), false);
        let mut outgoing_events = client_service_conn.outgoing_transfer_events();
        client_service_conn.send(payload_a);

        // Wait for completion
        loop {
            match outgoing_events.recv().await {
                Ok((id, state)) if id == payload_id_a => match state {
                    OutgoingTransferState::TransferComplete => break,
                    OutgoingTransferState::TransferFailed => panic!("Failed to send payload A"),
                    _ => {}
                },
                _ => {}
            }
        }

        // 6. Verify Server 1 receives Data A
        let incoming = incoming_connections1.recv().await;
        assert!(incoming.is_some());
        let (_, mut server_service_conn, _) = incoming.unwrap(); // This is the persistent service connection

        let mut rx = server_service_conn.on_incoming_transfer_event().unwrap();
        match rx.recv().await.unwrap() {
            IncomingTransferEvent::TransferStart(id, ..) => assert_eq!(id, payload_id_a),
            _ => panic!("Expected TransferStart A"),
        }
        match rx.recv().await.unwrap() {
            IncomingTransferEvent::TransferEvent(
                id,
                IncomingTransferState::PayloadReceived { payload },
            ) => {
                assert_eq!(id, payload_id_a);
                if let PayloadContent::Bytes(data) = payload.content() {
                    assert_eq!(*data, payload_content_a);
                }
            }
            _ => panic!("Expected PayloadReceived A"),
        }

        // 7. Start Server 2 (UDP) - Simulating Migration Target, e.g. WIFI
        // We bind to port 0 to let OS choose
        let udp_socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = udp_socket.local_addr().unwrap();
        let _server2 = server_proto
            .setup_server_through_socket(ServerSocket::Udp(Arc::new(udp_socket)))
            .await
            .expect("Failed to setup server 2");
        // We don't need to listen to incoming_connections2 because reconnection uses the existing session registry
        // and should route data to `server_service_conn` which we obtained from server1.

        // 8. Client Reconnects (Migrates) to UDP
        let signaling_channel = client_service_conn.associated_signaling_channel();
        let signaling_channel = signaling_channel.lock().await;

        signaling_channel
            .reconnect(ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
                server_socket_addr: server_addr,
                local_ip_addr: None,
            }))
            .await
            .expect("Failed to reconnect");

        // 9. Send Data B (UDP Link)
        let payload_id_b = PayloadId(222);
        let payload_content_b = vec![0xBB];
        let payload_b =
            Payload::new(payload_id_b, PayloadContent::Bytes(payload_content_b.clone()), false);

        client_service_conn.send(payload_b);

        // Wait for completion
        loop {
            match outgoing_events.recv().await {
                Ok((id, state)) if id == payload_id_b => match state {
                    OutgoingTransferState::TransferComplete => break,
                    OutgoingTransferState::TransferFailed => panic!("Failed to send payload B"),
                    _ => {}
                },
                _ => {}
            }
        }

        // 10. Verify Server receives Data B on the SAME service connection
        match rx.recv().await.unwrap() {
            IncomingTransferEvent::TransferStart(id, ..) => assert_eq!(id, payload_id_b),
            _ => panic!("Expected TransferStart B"),
        }
        match rx.recv().await.unwrap() {
            IncomingTransferEvent::TransferEvent(
                id,
                IncomingTransferState::PayloadReceived { payload },
            ) => {
                assert_eq!(id, payload_id_b);
                if let PayloadContent::Bytes(data) = payload.content() {
                    assert_eq!(*data, payload_content_b);
                }
            }
            _ => panic!("Expected PayloadReceived B"),
        }
    })
    .await
    .expect("Test timed out after 3 minutes");
}
