// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::discovery::fast_init_adv::{DiscoveryType, MockFastInitAdv};
use crate::discovery::manager::DiscoveryManagerImpl;
use crate::discovery::{DiscoveryEnginePriority, DiscoveryManager, MockDiscoveryEngine, ServiceId};
use crate::fakes::presence_device_info;
use crate::medium::ConnectionInfo;
use crate::ranging::{MockRangingManager, RangingHandle};
use crate::{
    DeviceCapability, DeviceInfo, DiscoveryEvent, DiscoveryPriority, DiscoveryProtocol,
    DiscoveryRequest, Proximity, ProximityInfo, RangingAccuracy, RangingAccuracyRequirement,
    VisibilityScope, ZoneRequest,
};
use async_trait::async_trait;
use futures::FutureExt;
use identity_common::definitions::{ProviderName, VisibilityLevel};
use identity_manager::types::IdentityHandle;
use mockall::predicate::*;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

// Fake RangingHandle for testing
#[derive(Clone)]
struct FakeRangingHandle {
    proximity_sender: watch::Sender<Option<ProximityInfo>>,
    ranging_accuracy_requirement: Arc<Mutex<RangingAccuracyRequirement>>,
}

#[async_trait]
impl RangingHandle for FakeRangingHandle {
    fn proximity(&self) -> watch::Receiver<Option<ProximityInfo>> {
        self.proximity_sender.subscribe()
    }

    fn update_accuracy(&self, accuracy: RangingAccuracyRequirement) {
        *self.ranging_accuracy_requirement.lock().unwrap() = accuracy;
    }
}

impl FakeRangingHandle {
    fn new(accuracy: RangingAccuracyRequirement) -> Self {
        let (proximity_sender, _) = watch::channel(None);
        Self { proximity_sender, ranging_accuracy_requirement: Arc::new(Mutex::new(accuracy)) }
    }

    fn update_proximity(&self, proximity: Option<ProximityInfo>) {
        self.proximity_sender.send(proximity).unwrap();
    }
}

// Test data builders
fn presence_request(service_id: ServiceId) -> DiscoveryRequest {
    DiscoveryRequest::new(
        DiscoveryProtocol::Presence { service_id },
        DiscoveryPriority::Active,
        VisibilityScope::SelfScope { provider: None },
        None,
        HashSet::new(),
    )
}

#[tokio::test]
async fn test_new_handle_success_update_request_success() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let ranging_manager = MockRangingManager::new();
    let capabilities = HashSet::from([DeviceCapability::Camera]);

    let (_device_tx, device_rx) = watch::channel(HashMap::new());
    engine.expect_discovered_device_info_list().return_const(device_rx);
    engine
        .expect_set_priority()
        .with(eq(DiscoveryEnginePriority::Active))
        .times(1)
        .returning(|_| Ok(()));
    fast_init_adv
        .expect_set_fast_init_adv()
        .with(
            eq(HashSet::from([ServiceId::from(1)])),
            eq(DiscoveryType::Active),
            eq(capabilities.clone()),
        )
        .times(1)
        .return_const(());
    engine
        .expect_set_priority()
        .with(eq(DiscoveryEnginePriority::Passive))
        .times(1)
        .returning(|_| Ok(()));
    fast_init_adv.expect_disable_fast_init_adv().times(1).return_const(());

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let mut request = presence_request(ServiceId::from(1));
    request.required_capabilities = capabilities;

    let handle = manager.new_handle(request).await.unwrap();

    let mut request = presence_request(ServiceId::from(1));
    request.priority = DiscoveryPriority::Passive;

    assert!(handle.update(request).await.is_ok());
}

#[tokio::test]
async fn test_device_reported_immediately_without_zone_request() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let mut ranging_manager = MockRangingManager::new();

    let (device_tx, device_rx) = watch::channel(HashMap::new());

    engine.expect_set_priority().returning(|_| Ok(()));
    engine.expect_discovered_device_info_list().return_const(device_rx);
    fast_init_adv.expect_set_fast_init_adv().return_const(());
    ranging_manager.expect_new_handle().never();

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let request = presence_request(ServiceId::from(1));
    let mut handle = manager.new_handle(request).await.unwrap();
    let mut events = handle.events().unwrap();

    let (device_unique_id, device_info) = presence_device_info(1, ServiceId::from(1));
    let mut devices = HashMap::new();
    devices.insert(device_unique_id.clone(), device_info.clone());
    device_tx.send(devices).unwrap();

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Discovered { .. }));

    device_tx.send(HashMap::new()).unwrap();

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Lost { .. }));
}

#[tokio::test]
async fn test_device_reported_only_when_in_proximity() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let mut ranging_manager = MockRangingManager::new();

    let (device_tx, device_rx) = watch::channel(HashMap::new());

    engine.expect_set_priority().returning(|_| Ok(()));
    engine.expect_discovered_device_info_list().return_const(device_rx);
    engine.expect_rssi_for_device().returning(|_| {
        let (_tx, rx) = mpsc::channel(1);
        Some(rx)
    });
    fast_init_adv.expect_set_fast_init_adv().return_const(());
    let ranging_handle = FakeRangingHandle::new(RangingAccuracyRequirement::BestEfforts);
    let ranging_handle_clone = ranging_handle.clone();
    ranging_manager
        .expect_new_handle()
        .times(1)
        .returning(move |_, _, _| Box::new(ranging_handle_clone.clone()));

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let mut request = presence_request(ServiceId::from(1));
    let zone_request = ZoneRequest {
        proximity: Proximity::WithInReach,
        ranging_accuracy_requirement: RangingAccuracyRequirement::BestEfforts,
    };
    request.zone_request = Some(zone_request);

    let mut handle = manager.new_handle(request).await.unwrap();
    let mut events = handle.events().unwrap();

    let (device_unique_id, device_info) = presence_device_info(1, ServiceId::from(1));
    let mut devices = HashMap::new();
    devices.insert(device_unique_id, device_info);
    device_tx.send(devices).unwrap();
    sleep(Duration::from_millis(50)).await;

    assert!(events.recv().now_or_never().is_none());

    ranging_handle.update_proximity(Some(ProximityInfo {
        proximity: Proximity::Far,
        accuracy: RangingAccuracy::Low,
    }));
    sleep(Duration::from_millis(50)).await;
    assert!(events.recv().now_or_never().is_none());

    ranging_handle.update_proximity(Some(ProximityInfo {
        proximity: Proximity::WithInReach,
        accuracy: RangingAccuracy::High,
    }));

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Discovered { .. }));

    ranging_handle.update_proximity(Some(ProximityInfo {
        proximity: Proximity::Far,
        accuracy: RangingAccuracy::Low,
    }));

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Lost { .. }));
}

#[tokio::test]
async fn test_handle_close_stops_discovery_if_no_handles_left() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let ranging_manager = MockRangingManager::new();
    let (_device_tx, device_rx) = watch::channel(HashMap::new());
    engine.expect_discovered_device_info_list().return_const(device_rx);
    fast_init_adv.expect_disable_fast_init_adv().return_const(());

    {
        let mut seq = mockall::Sequence::new();
        engine
            .expect_set_priority()
            .with(eq(DiscoveryEnginePriority::Passive))
            .times(1)
            .in_sequence(&mut seq)
            .returning(|_| Ok(()));
        engine
            .expect_set_priority()
            .with(eq(DiscoveryEnginePriority::Off))
            .times(1)
            .in_sequence(&mut seq)
            .returning(|_| Ok(()));
    }

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let mut request = presence_request(ServiceId::from(1));
    request.priority = DiscoveryPriority::Passive;
    let handle = manager.new_handle(request).await.unwrap();

    handle.close().await;
    // allow time for the manager to process the drop
    sleep(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn test_device_updated_event() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let ranging_manager = MockRangingManager::new();

    let (device_tx, device_rx) = watch::channel(HashMap::new());

    engine.expect_set_priority().returning(|_| Ok(()));
    engine.expect_discovered_device_info_list().return_const(device_rx);
    fast_init_adv.expect_set_fast_init_adv().return_const(());

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let request = presence_request(ServiceId::from(1));
    let mut handle = manager.new_handle(request).await.unwrap();
    let mut events = handle.events().unwrap();

    let (device_unique_id, mut device_info) = presence_device_info(1, ServiceId::from(1));
    let mut devices = HashMap::new();
    devices.insert(device_unique_id.clone(), device_info.clone());
    device_tx.send(devices).unwrap();

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Discovered { .. }));

    // Update device name
    device_info.device_properties.as_mut().unwrap().device_name = "New Name".to_string();
    let mut devices = HashMap::new();
    devices.insert(device_unique_id.clone(), device_info.clone());
    device_tx.send(devices).unwrap();

    let event = events.recv().await.unwrap();
    assert!(matches!(event, DiscoveryEvent::Update { device } if matches!(device.device_info(),
            DeviceInfo::Presence {name, ..} if name == "New Name")));
}

#[tokio::test]
async fn test_lookup_connection_prerequisites_found() {
    let mut engine = MockDiscoveryEngine::new();
    let mut fast_init_adv = MockFastInitAdv::new();
    let ranging_manager = MockRangingManager::new();
    let (device_tx, device_rx) = watch::channel(HashMap::new());
    engine.expect_discovered_device_info_list().return_const(device_rx);
    engine.expect_set_priority().returning(|_| Ok(()));
    fast_init_adv.expect_set_fast_init_adv().return_const(());

    let manager = DiscoveryManagerImpl::new(
        Arc::new(engine),
        Arc::new(ranging_manager),
        Arc::new(fast_init_adv),
    );

    let request = presence_request(ServiceId::from(1));
    let mut handle = manager.new_handle(request.clone()).await.unwrap();
    let mut events = handle.events().unwrap();

    let (device_unique_id, mut device_info) = presence_device_info(1, ServiceId::from(1));
    device_info
        .connection_info_list
        .push(ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 });
    let identity_handle =
        IdentityHandle::new(123, ProviderName::default(), VisibilityLevel::SelfScope);
    let device_properties = device_info.device_properties.as_mut().unwrap();
    let _ = device_properties
        .identity_handle_map
        .insert(VisibilityScope::SelfScope { provider: None }, Some(identity_handle.clone()));
    let mut devices = HashMap::new();
    devices.insert(device_unique_id.clone(), device_info.clone());
    device_tx.send(devices).unwrap();

    let event = events.recv().await.unwrap();
    let result = if let DiscoveryEvent::Discovered { device } = event {
        manager.lookup_connection_prerequisites(&device)
    } else {
        panic!("Unexpected event: {event:?}");
    };

    assert!(result.is_some());
    let prerequisites = result.unwrap();
    assert_eq!(prerequisites.device_unique_id, device_unique_id);
    assert_eq!(prerequisites.protocol, request.protocol);
    assert_eq!(prerequisites.identity_handle, Some(identity_handle));
}
