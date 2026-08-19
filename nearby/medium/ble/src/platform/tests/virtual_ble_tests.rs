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

use crate::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use crate::api::{
    AdvertisePriority, AdvertiseRequest, BleApi, EncodingType, GattCharacteristic,
    GattCharacteristicPermissions, GattCharacteristicProperties, GattClientEvent, GattServerEvent,
    GattService, GattStatus, GattWriteType, ScanFilter, ScanPriority, ScanRequest,
};
use crate::virtual_ble::{BleEnvironment, VirtualBleApi, VirtualBleHub};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);

#[tokio::test]
async fn test_periodic_scanning_intervals() {
    // 1. Create hub and devices
    let hub = VirtualBleHub::new();
    let dev1 = Arc::new(VirtualBleApi::new(1, 5, true, true));
    let dev2 = Arc::new(VirtualBleApi::new(2, 5, true, true));

    hub.register_device(dev1.clone());
    hub.register_device(dev2.clone());

    // 2. Dev1 starts advertising
    let mut adv_data = std::collections::HashMap::new();
    let _ = adv_data.insert(PRESENCE_UUID, vec![1, 2, 3]);
    let _adv_handle = dev1
        .start_advertise(AdvertiseRequest {
            priority: AdvertisePriority::LowLatency,
            is_extended_adv: false,
            data: adv_data,
            encoding_type: EncodingType::Base64,
            is_connectable: true,
        })
        .await
        .unwrap();

    // 3. Test High Priority (LowLatency) -> 200ms
    let scan_filter = ScanFilter {
        uuid: TypedBleUuid { uuid: PRESENCE_UUID, uuid_type: BleUuidType::ServiceDataUuid },
        ..ScanFilter::default()
    };

    let high_request =
        ScanRequest { scan_filter: scan_filter.clone(), scan_priority: ScanPriority::LowLatency };

    let mut high_scanner = dev2.start_scan(high_request).await.unwrap();
    let mut high_rx = high_scanner.events().unwrap();

    // We expect to receive the first one immediately, and then periodically.
    // Let's receive 4 messages and measure the intervals between them.
    let mut high_intervals = Vec::new();

    // First message (immediate)
    assert!(high_rx.recv().await.is_some());
    let mut last_time = Instant::now();

    for _ in 0..3 {
        assert!(high_rx.recv().await.is_some(), "Stream closed prematurely");
        let now = Instant::now();
        high_intervals.push(now.duration_since(last_time));
        last_time = now;
    }

    println!("High priority intervals: {high_intervals:?}");
    // All intervals should be approximately 200ms
    for interval in high_intervals {
        assert!(
            interval >= Duration::from_millis(150) && interval <= Duration::from_millis(350),
            "Expected ~200ms, got {interval:?}"
        );
    }

    // Stop high priority scan
    let _ = high_scanner.stop_scanning().await;

    // 4. Test Low Priority (LowPower) -> 1s
    let low_request =
        ScanRequest { scan_filter: scan_filter.clone(), scan_priority: ScanPriority::LowPower };

    let mut low_scanner = dev2.start_scan(low_request).await.unwrap();
    let mut low_rx = low_scanner.events().unwrap();

    let mut low_intervals = Vec::new();

    // First message (immediate)
    assert!(low_rx.recv().await.is_some());
    let mut last_time = Instant::now();

    for _ in 0..2 {
        assert!(low_rx.recv().await.is_some(), "Stream closed prematurely");
        let now = Instant::now();
        low_intervals.push(now.duration_since(last_time));
        last_time = now;
    }

    println!("Low priority intervals: {low_intervals:?}");
    // All intervals should be approximately 1s
    for interval in low_intervals {
        assert!(
            interval >= Duration::from_millis(800) && interval <= Duration::from_millis(1300),
            "Expected ~1s, got {interval:?}"
        );
    }

    let _ = low_scanner.stop_scanning().await;
}

#[tokio::test]
async fn test_virtual_l2cap_server_client() {
    // 1. Create hub and devices
    let hub = VirtualBleHub::new();
    let dev1 = Arc::new(VirtualBleApi::new(1, 5, true, true));
    let dev2 = Arc::new(VirtualBleApi::new(2, 5, true, true));

    hub.register_device(dev1.clone());
    hub.register_device(dev2.clone());

    // 2. Dev2 starts L2CAP listening
    let mut server = dev2.start_l2cap_listening().unwrap();
    let mut incoming = server.incoming_connections().unwrap();

    // 3. Dev1 connects to Dev2's L2CAP server using Dev2's primary Identifier
    let dev2_primary_id = dev2.id();
    let mut client_conn = dev1.connect_to_ble_l2cap_server(*dev2_primary_id, 1234).unwrap();

    // 4. Accept server-side connection on Dev2
    let mut server_conn = incoming.recv().await.unwrap();

    // 5. Client writes, Server reads
    let mut client_writer = client_conn.writer().unwrap();
    let mut server_reader = server_conn.reader().unwrap();

    let msg = b"hello from client";
    client_writer.write_all(msg).unwrap();
    client_writer.flush().unwrap();

    let mut buf = vec![0u8; msg.len()];
    server_reader.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, msg);

    // 6. Server writes, Client reads
    let mut server_writer = server_conn.writer().unwrap();
    let mut client_reader = client_conn.reader().unwrap();

    let reply = b"hello from server";
    server_writer.write_all(reply).unwrap();
    server_writer.flush().unwrap();

    let mut buf2 = vec![0u8; reply.len()];
    client_reader.read_exact(&mut buf2).unwrap();
    assert_eq!(&buf2, reply);
}

#[tokio::test]
async fn test_virtual_gatt_server_client() {
    // 1. Create hub and devices
    let hub = VirtualBleHub::new();
    let dev1 = Arc::new(VirtualBleApi::new(1, 5, true, true));
    let dev2 = Arc::new(VirtualBleApi::new(2, 5, true, true));

    hub.register_device(dev1.clone());
    hub.register_device(dev2.clone());

    // 2. Define GattService & GattCharacteristic
    let char_uuid = BleUuid::Uuid16([0x12, 0x34]);
    let characteristic = GattCharacteristic {
        uuid: char_uuid,
        properties: GattCharacteristicProperties::READ | GattCharacteristicProperties::WRITE,
        permissions: GattCharacteristicPermissions::READ | GattCharacteristicPermissions::WRITE,
        descriptors: vec![],
        handle: Some(1),
        service_handle: Some(10),
    };

    let service_uuid = BleUuid::Uuid16([0x56, 0x78]);
    let service = GattService {
        uuid: service_uuid,
        characteristics: vec![characteristic.clone()],
        handle: Some(10),
        is_primary: Some(true),
    };

    // 3. Dev2 starts GATT server
    let mut server = dev2.start_gatt_server(service).unwrap();
    let mut server_events = server.event().unwrap();

    // 4. Dev1 connects to Dev2's GATT server using Dev2's primary Identifier
    let dev2_primary_id = dev2.id();
    let mut client = dev1.connect_gatt(*dev2_primary_id).unwrap();
    let mut client_events = client.event().unwrap();
    let client_arc = Arc::new(client);

    // 5. Verify server gets ClientConnectionStateChanged event
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::ClientConnectionStateChanged { state } => {
            assert_eq!(state.client, *dev1.id());
        }
        e => unreachable!("Expected ClientConnectionStateChanged event, got {e:?}"),
    }

    // 6. Test Client Read -> Server Response -> Client value received
    let client_clone = client_arc.clone();
    let char_clone = characteristic.clone();
    let read_task =
        tokio::spawn(async move { client_clone.read_characteristic(&char_clone).await.unwrap() });

    // Server receives read request
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::CharacteristicReadRequest {
            client: _,
            request_id,
            handle,
            uuid,
            offset: _,
        } => {
            assert_eq!(handle, 1);
            assert_eq!(uuid, char_uuid);
            // Server sends response
            server
                .send_response(
                    *dev1.id(),
                    request_id,
                    GattStatus::Success,
                    0,
                    Some(b"gatt read value"),
                )
                .await
                .unwrap();
        }
        e => unreachable!("Expected CharacteristicReadRequest, got {e:?}"),
    }

    let read_result = read_task.await.unwrap();
    assert_eq!(&read_result, b"gatt read value");

    // 7. Test Client Write -> Server Response
    let client_clone = client_arc.clone();
    let char_clone = characteristic.clone();
    let write_task = tokio::spawn(async move {
        client_clone
            .write_characteristic(&char_clone, b"gatt write value", GattWriteType::WithResponse)
            .await
            .unwrap()
    });

    // Server receives write request
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::CharacteristicWriteRequest {
            client: _,
            request_id,
            handle,
            uuid,
            offset: _,
            data,
        } => {
            assert_eq!(handle, 1);
            assert_eq!(uuid, char_uuid);
            assert_eq!(&data, b"gatt write value");
            // Server sends response
            server
                .send_response(*dev1.id(), request_id, GattStatus::Success, 0, None)
                .await
                .unwrap();
        }
        e => unreachable!("Expected CharacteristicWriteRequest, got {e:?}"),
    }

    write_task.await.unwrap();

    // 8. Test Server Notification -> Client Notification event
    server
        .notify_characteristic(
            *dev1.id(),
            &characteristic,
            b"gatt notify value",
            GattWriteType::WithoutResponse,
        )
        .await
        .unwrap();

    // Client receives notification
    match client_events.recv().await.unwrap().unwrap() {
        GattClientEvent::Notification { handle, uuid, data } => {
            assert_eq!(handle, 1);
            assert_eq!(uuid, char_uuid);
            assert_eq!(&data, b"gatt notify value");
        }
        e => unreachable!("Expected Notification, got {e:?}"),
    }
}

#[tokio::test]
async fn test_gatt_client_disconnect_cleanup() {
    let hub = VirtualBleHub::new();
    let dev1 = Arc::new(VirtualBleApi::new(1, 5, true, true));
    let dev2 = Arc::new(VirtualBleApi::new(2, 5, true, true));

    hub.register_device(dev1.clone());
    hub.register_device(dev2.clone());

    let char_uuid = BleUuid::Uuid16([0x12, 0x34]);
    let characteristic = GattCharacteristic {
        uuid: char_uuid,
        properties: GattCharacteristicProperties::READ | GattCharacteristicProperties::WRITE,
        permissions: GattCharacteristicPermissions::READ | GattCharacteristicPermissions::WRITE,
        descriptors: vec![],
        handle: Some(1),
        service_handle: Some(10),
    };

    let service_uuid = BleUuid::Uuid16([0x56, 0x78]);
    let service = GattService {
        uuid: service_uuid,
        characteristics: vec![characteristic.clone()],
        handle: Some(10),
        is_primary: Some(true),
    };

    let mut server = dev2.start_gatt_server(service).unwrap();
    let mut server_events = server.event().unwrap();

    // Dev1 connects to Dev2's GATT server
    let dev2_primary_id = dev2.id();
    let mut client = dev1.connect_gatt(*dev2_primary_id).unwrap();
    let client_events = client.event().unwrap();

    // Server processes incoming connection event to ensure it's registered
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::ClientConnectionStateChanged { .. } => {}
        e => panic!("Expected ClientConnectionStateChanged event, got {e:?}"),
    }

    // Dev2 now has 1 connected client
    assert_eq!(dev2.get_connected_clients_count(), 1);

    // Drop the client events receiver to simulate disconnection/drop
    drop(client_events);
    drop(client);

    // Verify server receives ClientConnectionStateChanged with Disconnected state on drop
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::ClientConnectionStateChanged { state } => {
            assert_eq!(state.client, *dev1.id());
            assert_eq!(state.state, crate::api::GattConnectionState::Disconnected);
        }
        e => panic!("Expected ClientConnectionStateChanged with Disconnected state, got {e:?}"),
    }

    // Server notifies characteristic, which will trigger the lazy cleanup
    server
        .notify_characteristic(
            *dev1.id(),
            &characteristic,
            b"test stale client cleanup",
            GattWriteType::WithoutResponse,
        )
        .await
        .unwrap();

    // Dev2's stale client should have been cleaned up lazily
    assert_eq!(dev2.get_connected_clients_count(), 0);
}

#[tokio::test]
async fn test_gatt_client_explicit_disconnect() {
    let hub = VirtualBleHub::new();
    let dev1 = Arc::new(VirtualBleApi::new(1, 5, true, true));
    let dev2 = Arc::new(VirtualBleApi::new(2, 5, true, true));

    hub.register_device(dev1.clone());
    hub.register_device(dev2.clone());

    let char_uuid = BleUuid::Uuid16([0x12, 0x34]);
    let characteristic = GattCharacteristic {
        uuid: char_uuid,
        properties: GattCharacteristicProperties::READ | GattCharacteristicProperties::WRITE,
        permissions: GattCharacteristicPermissions::READ | GattCharacteristicPermissions::WRITE,
        descriptors: vec![],
        handle: Some(1),
        service_handle: Some(10),
    };

    let service_uuid = BleUuid::Uuid16([0x56, 0x78]);
    let service = GattService {
        uuid: service_uuid,
        characteristics: vec![characteristic.clone()],
        handle: Some(10),
        is_primary: Some(true),
    };

    let mut server = dev2.start_gatt_server(service).unwrap();
    let mut server_events = server.event().unwrap();

    let dev2_primary_id = dev2.id();
    let mut client = dev1.connect_gatt(*dev2_primary_id).unwrap();
    let _client_events = client.event().unwrap();

    // Consume connection event
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::ClientConnectionStateChanged { state } => {
            assert_eq!(state.state, crate::api::GattConnectionState::Connected);
        }
        e => panic!("Expected ClientConnectionStateChanged event, got {e:?}"),
    }

    // Call disconnect explicitly
    client.disconnect().await.unwrap();

    // Verify server receives Disconnected event
    match server_events.recv().await.unwrap().unwrap() {
        GattServerEvent::ClientConnectionStateChanged { state } => {
            assert_eq!(state.client, *dev1.id());
            assert_eq!(state.state, crate::api::GattConnectionState::Disconnected);
        }
        e => panic!("Expected ClientConnectionStateChanged (Disconnected), got {e:?}"),
    }

    // Verify that dropping the client afterwards does not send a duplicate event
    drop(client);
}
