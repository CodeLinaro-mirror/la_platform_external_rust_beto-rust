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

use crate::discovery::DeviceUniqueId;
use crate::medium::ConnectionInfo;
use crate::session::v0_3::connection_info_monitor::ConnectionInfoMonitor;
use identity_manager::types::StableDeviceId;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use tokio::sync::watch;

#[tokio::test]
async fn test_subscribe_with_multiple_devices() {
    let device_id_1 = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let device_id_2 = DeviceUniqueId::Stable(StableDeviceId::new([2; 16]));
    let conn_info =
        ConnectionInfo::Udp { ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), port: 8080 };

    let mut initial_map = HashMap::new();
    initial_map.insert(device_id_1.clone(), vec![conn_info.clone()]);
    let (tx, rx) = watch::channel(initial_map);
    let monitor = ConnectionInfoMonitor::new(rx);

    let mut sub_rx_1 = monitor.subscribe(&device_id_1);
    let mut sub_rx_2 = monitor.subscribe(&device_id_2);

    // Update global map for device_id_2 only
    let mut new_map = HashMap::new();
    new_map.insert(device_id_1.clone(), vec![conn_info.clone()]);
    new_map.insert(device_id_2.clone(), vec![conn_info.clone()]);
    tx.send(new_map).unwrap();

    // sub_rx_2 should receive change
    assert!(sub_rx_2.changed().await.is_ok());
    assert_eq!(sub_rx_2.borrow().as_slice(), std::slice::from_ref(&conn_info));

    // sub_rx_1 should not be woken up because its value didn't change
    assert!(tokio::time::timeout(tokio::time::Duration::from_millis(50), sub_rx_1.changed())
        .await
        .is_err());
}

#[tokio::test]
async fn test_unsubscribe() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let conn_info =
        ConnectionInfo::Udp { ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), port: 8080 };

    let (tx, rx) = watch::channel(HashMap::new());
    let monitor = ConnectionInfoMonitor::new(rx);

    let sub_rx = monitor.subscribe(&device_id);
    assert!(sub_rx.borrow().is_empty());
    assert_eq!(monitor.tracked_devices_count(), 1);

    drop(sub_rx);

    let mut new_map = HashMap::new();
    new_map.insert(device_id.clone(), vec![conn_info.clone()]);
    tx.send(new_map).unwrap();
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    assert_eq!(monitor.tracked_devices_count(), 0);
}

#[tokio::test]
async fn test_resubscribe() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let conn_info_1 =
        ConnectionInfo::Udp { ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), port: 8080 };
    let conn_info_2 =
        ConnectionInfo::Udp { ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2)), port: 9090 };

    let (tx, rx) = watch::channel(HashMap::new());
    let monitor = ConnectionInfoMonitor::new(rx);

    // 1. Subscribe initially
    let mut sub_rx_1 = monitor.subscribe(&device_id);
    assert!(sub_rx_1.borrow().is_empty());

    // 2. Update connection info
    let mut map_1 = HashMap::new();
    map_1.insert(device_id.clone(), vec![conn_info_1.clone()]);
    tx.send(map_1).unwrap();

    assert!(sub_rx_1.changed().await.is_ok());
    assert_eq!(sub_rx_1.borrow().as_slice(), std::slice::from_ref(&conn_info_1));

    // 3. Unsubscribe by dropping the receiver
    drop(sub_rx_1);

    // Trigger a change in the global map to wake up the monitor's background loop so it cleans up dropped senders
    let mut map_cleanup = HashMap::new();
    map_cleanup.insert(device_id.clone(), vec![conn_info_1.clone()]);
    tx.send(map_cleanup).unwrap();
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    assert_eq!(monitor.tracked_devices_count(), 0);

    // 4. Re-subscribe
    let mut sub_rx_2 = monitor.subscribe(&device_id);
    // The new subscription should instantly reflect the current state in the listener map
    assert_eq!(sub_rx_2.borrow().as_slice(), std::slice::from_ref(&conn_info_1));

    // 5. Update again to verify the re-subscribed channel receives updates
    let mut map_2 = HashMap::new();
    map_2.insert(device_id.clone(), vec![conn_info_1.clone(), conn_info_2.clone()]);
    tx.send(map_2).unwrap();

    assert!(sub_rx_2.changed().await.is_ok());
    assert_eq!(sub_rx_2.borrow().as_slice(), &[conn_info_1, conn_info_2]);
}
