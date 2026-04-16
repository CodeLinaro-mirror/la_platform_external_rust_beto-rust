// Copyright 2025 Google LLC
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

use crate::broadcast::engine::{
    BroadcastEngineImpl, BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS,
};
use crate::broadcast::{
    server_id, BroadcastEngine, BroadcastEngineRequest, BroadcastEngineRequestPerIdentity,
};
use crate::connection::CommunicationProtocol;
use crate::discovery::fast_init_adv::{DiscoveryType, FastInitAdv};
use crate::medium::{BroadcastMedium, ConnectionServerId, ContentTypeHint};
use crate::medium::{
    BroadcastMediumRequest, BroadcastPriority, ConnectionServerInfo, ConnectionServerType,
    MockMediumManager,
};
use crate::system_state::{MockSystemStateProvider, ScreenState};
use crate::{ServiceId, VisibilityLevel, VisibilityScope};
use identity_codec::api::MockCodec;
use identity_codec::types::{AdvertisementServiceData, EncodingRequest};
use mockall::predicate::eq;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio::time::{advance, sleep};

static PRIVATE_V0_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![1, 2, 3]);
static PRIVATE_V1_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![4, 5, 6]);
static CONTACT_V0_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![2, 3, 1]);
static CONTACT_V1_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![5, 6, 4]);
static INSTANT_ON_LOST_V0_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![10, 11, 12]);
static INSTANT_ON_LOST_V1_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![13, 14, 15]);
static FAST_INIT_ADV: LazyLock<Vec<u8>> = LazyLock::new(|| vec![16, 17, 18]);

/// A test harness that holds the mock dependencies for the BroadcastEngine.
struct TestHarness {
    identity_codec: MockCodec,
    medium_manager: MockMediumManager,
    system_state_provider: MockSystemStateProvider,
    // Senders to simulate system events
    #[allow(dead_code)]
    screen_state_tx: watch::Sender<ScreenState>,
}

/// A helper function to set up the mock dependencies for the BroadcastEngine.
fn setup(screen_state: ScreenState, _is_charging: bool) -> TestHarness {
    let _ = env_logger::builder().is_test(true).try_init();
    let mut identity_codec = MockCodec::new();
    let mut medium_manager = MockMediumManager::new();
    let mut system_state_provider = MockSystemStateProvider::new();

    // Mock for system state provider
    let (screen_state_tx, screen_state_rx) = watch::channel(screen_state);
    system_state_provider.expect_observe_screen_state().return_const(screen_state_rx);

    medium_manager.expect_supported_broadcast_mediums().return_const(vec![
        BroadcastMedium::BleLegacy,
        BroadcastMedium::BleExtended,
        BroadcastMedium::Mdns,
        BroadcastMedium::WifiAware,
    ]);
    medium_manager.expect_supported_connection_server_types().return_const(vec![
        ConnectionServerType::L2cap,
        ConnectionServerType::Gatt,
        ConnectionServerType::Udp,
        ConnectionServerType::Tcp,
    ]);

    setup_default_expectations(&mut identity_codec);

    TestHarness { identity_codec, medium_manager, system_state_provider, screen_state_tx }
}

fn setup_default_expectations(identity_codec: &mut MockCodec) {
    identity_codec.expect_encode_with_visibility().returning(|req| {
        match req {
            EncodingRequest::V0 { visibility, data_elements } => {
                let data = match visibility {
                    VisibilityLevel::SelfScope => PRIVATE_V0_ADV.to_vec(),
                    VisibilityLevel::Contact => CONTACT_V0_ADV.to_vec(),
                    _ => {
                        vec![0, 0, 0]
                    }
                };
                if !data_elements.is_empty() {
                    Ok(AdvertisementServiceData { data })
                } else {
                    Ok(AdvertisementServiceData { data: INSTANT_ON_LOST_V0_ADV.to_vec() })
                }
            }
            EncodingRequest::V1 { data_elements } => {
                if !data_elements.is_empty()
                    && data_elements.keys().all(|s| s.level() <= VisibilityLevel::SelfScope)
                {
                    if data_elements.iter().all(|(_, data_elements)| !data_elements.is_empty()) {
                        Ok(AdvertisementServiceData { data: PRIVATE_V1_ADV.to_vec() })
                    } else {
                        Ok(AdvertisementServiceData { data: INSTANT_ON_LOST_V1_ADV.to_vec() })
                    }
                } else if !data_elements.is_empty()
                    && data_elements.keys().all(|s| s.level() <= VisibilityLevel::Contact)
                {
                    if data_elements.iter().all(|(_, data_elements)| !data_elements.is_empty()) {
                        Ok(AdvertisementServiceData { data: CONTACT_V1_ADV.to_vec() })
                    } else {
                        Ok(AdvertisementServiceData { data: INSTANT_ON_LOST_V1_ADV.to_vec() })
                    }
                } else {
                    // This branch is taken for public visibilities, or when data_elements is empty.
                    if data_elements.is_empty() {
                        Ok(AdvertisementServiceData { data: INSTANT_ON_LOST_V1_ADV.to_vec() })
                    } else {
                        // For visibilities other than private/contact
                        Ok(AdvertisementServiceData { data: vec![0, 0, 0] })
                    }
                }
            }
            EncodingRequest::Control { .. } => {
                Ok(AdvertisementServiceData { data: FAST_INIT_ADV.to_vec() })
            }
            _ => Ok(AdvertisementServiceData { data: vec![0, 0, 0] }),
        }
    });
}

/// A predicate function for `mockall` to verify that the broadcast requests match
/// an expected set of low-priority broadcasts on standard mediums.
fn is_expected_low_priority_broadcast(
    reqs: &[BroadcastMediumRequest],
    expected_v0_content: Vec<u8>,
    expected_v1_content: Vec<u8>,
) -> bool {
    let mut sorted_reqs = reqs.to_owned();
    // Sort by medium to have a deterministic order for comparison.
    sorted_reqs.sort_by_key(|r| r.medium);
    let expected_requests = vec![
        BroadcastMediumRequest {
            medium: BroadcastMedium::BleLegacy,
            content: expected_v0_content,
            content_type_hint: ContentTypeHint::Up,
            server_info: Some(ConnectionServerInfo::L2cap { psm: 123 }),
        },
        BroadcastMediumRequest {
            medium: BroadcastMedium::BleExtended,
            content: expected_v1_content.clone(),
            content_type_hint: ContentTypeHint::Up,
            server_info: Some(ConnectionServerInfo::L2cap { psm: 123 }),
        },
        BroadcastMediumRequest {
            medium: BroadcastMedium::Mdns,
            content: expected_v1_content,
            content_type_hint: ContentTypeHint::Up,
            server_info: Some(ConnectionServerInfo::Udp { server_port: 1234 }),
        },
    ];
    sorted_reqs == expected_requests
}

fn is_expected_low_priority_broadcast_no_server_info(
    reqs: &[BroadcastMediumRequest],
    expected_v0_content: Vec<u8>,
    expected_v1_content: Vec<u8>,
) -> bool {
    let mut sorted_reqs = reqs.to_owned();
    // Sort by medium to have a deterministic order for comparison.
    sorted_reqs.sort_by_key(|r| r.medium);
    let expected_requests = vec![
        BroadcastMediumRequest {
            medium: BroadcastMedium::BleLegacy,
            content: expected_v0_content,
            content_type_hint: ContentTypeHint::Up,
            server_info: None,
        },
        BroadcastMediumRequest {
            medium: BroadcastMedium::BleExtended,
            content: expected_v1_content.clone(),
            content_type_hint: ContentTypeHint::Up,
            server_info: None,
        },
        BroadcastMediumRequest {
            medium: BroadcastMedium::Mdns,
            content: expected_v1_content,
            content_type_hint: ContentTypeHint::Up,
            server_info: None,
        },
    ];
    sorted_reqs == expected_requests
}

#[tokio::test(start_paused = true)]
#[cfg(all(feature = "encrypted_identity", not(feature = "apple")))]
async fn set_request_starts_servers_and_broadcasts() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);

    // This test verifies the core "server-then-advertisement" flow.
    let mut seq = mockall::Sequence::new();

    // 1. Engine asks MediumManager to update servers.
    // Based on the default state (unlocked screen, not charging), it should ask for
    // GATT, L2CAP, and LAN servers for background broadcasting.
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    let expected_servers = HashMap::from([
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
            (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        ),
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::Udp),
            (CommunicationProtocol::Unified, ConnectionServerType::Udp),
        ),
    ]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| {
            // 2. MediumManager returns the info for the started servers.
            Box::pin(async {
                Ok(HashMap::from([
                    (
                        server_id(CommunicationProtocol::Unified, ConnectionServerType::Udp),
                        ConnectionServerInfo::Udp { server_port: 1234 },
                    ),
                    (
                        server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
                        ConnectionServerInfo::L2cap { psm: 123 },
                    ),
                ]))
            })
        });

    // 3. Engine asks MediumManager to update broadcasts with the new server info.
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && is_expected_low_priority_broadcast(
                    reqs,
                    PRIVATE_V0_ADV.clone(),
                    PRIVATE_V1_ADV.clone(),
                )
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::SelfScope { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    // Allow time for the engine's background tasks to process screen on/off etc.
    sleep(Duration::from_millis(100)).await;

    let result = engine.set_request(request).await;

    // Assert
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
#[cfg(all(feature = "encrypted_identity", not(feature = "apple")))]
async fn set_request_with_screen_locked_uses_low_power_broadcast() {
    // Arrange
    let mut harness = setup(ScreenState::Locked, false);

    let mut seq = mockall::Sequence::new();

    // 1. Engine asks MediumManager to update servers.
    // With screen locked, it should only ask for GATT.
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    let expected_servers = HashMap::from([(
        server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
    )]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|reqs| {
            let server_configs = create_default_server_config(reqs);
            Box::pin(async { Ok(server_configs) })
        });

    // 3. Engine asks MediumManager to update broadcasts.
    // With screen locked, it should only use BleLegacy.
    harness
        .medium_manager
        .expect_update_broadcast()
        .with(
            eq(BroadcastPriority::Low),
            eq(vec![BroadcastMediumRequest {
                medium: BroadcastMedium::BleLegacy,
                content: PRIVATE_V0_ADV.clone(),
                content_type_hint: ContentTypeHint::Up,
                server_info: Some(ConnectionServerInfo::L2cap { psm: 123 }),
            }]),
        )
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    // Request includes Contact visibility, but it should be capped at Private due to screen lock.
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::Contact { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    // Allow time for the engine's background tasks to process screen on/off etc.
    sleep(Duration::from_millis(100)).await;

    let result = engine.set_request(request).await;

    // Assert
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
#[cfg(all(feature = "encrypted_identity", not(feature = "apple")))]
async fn screen_locking_downgrades_broadcast() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);
    let mut seq = mockall::Sequence::new();

    // --- Initial Setup (Background mode) ---
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    let expected_servers_unlocked = HashMap::from([
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
            (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        ),
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::Udp),
            (CommunicationProtocol::Unified, ConnectionServerType::Udp),
        ),
    ]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers_unlocked))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|reqs| {
            let server_configs = create_default_server_config(reqs);
            Box::pin(async { Ok(server_configs) })
        });
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && is_expected_low_priority_broadcast(
                    reqs,
                    PRIVATE_V0_ADV.clone(),
                    PRIVATE_V1_ADV.clone(),
                )
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // --- Downgrade Expectations (Screen Locked) ---
    // 1. Servers are stopped.
    let expected_servers_locked = HashMap::from([(
        server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
    )]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers_locked))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| {
            Box::pin(async {
                Ok(HashMap::from([(
                    server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
                    ConnectionServerInfo::L2cap { psm: 1235 },
                )]))
            })
        });

    // 2. Broadcasts are updated to low-power (BleLegacy only) with instant-on-lost.
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && HashSet::from_iter(reqs.clone().into_iter())
                    == HashSet::from([
                        BroadcastMediumRequest {
                            medium: BroadcastMedium::Mdns,
                            content: INSTANT_ON_LOST_V1_ADV.clone(),
                            content_type_hint: ContentTypeHint::Up,
                            server_info: Some(ConnectionServerInfo::Udp { server_port: 1234 }),
                        },
                        BroadcastMediumRequest {
                            medium: BroadcastMedium::BleLegacy,
                            content: PRIVATE_V0_ADV.clone(),
                            content_type_hint: ContentTypeHint::Up,
                            server_info: Some(ConnectionServerInfo::L2cap { psm: 123 }),
                        },
                        BroadcastMediumRequest {
                            medium: BroadcastMedium::BleExtended,
                            content: INSTANT_ON_LOST_V1_ADV.clone(),
                            content_type_hint: ContentTypeHint::Up,
                            server_info: Some(ConnectionServerInfo::L2cap { psm: 123 }),
                        },
                    ])
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::SelfScope { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    // Allow time for the engine's background tasks to process the initial screen state.
    sleep(Duration::from_millis(100)).await;

    // Set the initial request
    engine.set_request(request).await.unwrap();

    // Now, lock the screen
    harness.screen_state_tx.send(ScreenState::Locked).unwrap();

    // Allow time for the screen state change to be processed
    sleep(Duration::from_millis(100)).await;

    // Assert: Mock expectations are verified on drop.
}

fn create_default_server_config(
    reqs: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
) -> HashMap<ConnectionServerId, ConnectionServerInfo> {
    let server_configs = reqs
        .iter()
        .filter_map(|(id, (_, req))| match req {
            ConnectionServerType::L2cap => Some((*id, ConnectionServerInfo::L2cap { psm: 123 })),
            ConnectionServerType::Udp => {
                Some((*id, ConnectionServerInfo::Udp { server_port: 1234 }))
            }
            _ => None,
        })
        .collect();
    server_configs
}

#[tokio::test(start_paused = true)]
async fn dedupe_hint_rotates_on_foreground_transition_after_timeout() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);
    harness.medium_manager.expect_update_connection_server().returning(|_| {
        Box::pin(async {
            Ok(HashMap::from([(
                server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
                ConnectionServerInfo::L2cap { psm: 1235 },
            )]))
        })
    });
    harness.medium_manager.expect_update_broadcast().returning(|_, _| Box::pin(async { Ok(()) }));

    // Dedupe hint rotation should be triggered only once.
    harness.identity_codec.expect_rotate_broadcast_session_id().times(1).return_const(());

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::Public,
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    // Allow initial state to settle and process the first request.
    sleep(Duration::from_millis(100)).await;
    engine.set_request(request).await.unwrap();
    sleep(Duration::from_millis(100)).await;

    engine.fast_init_detected(HashSet::from([ServiceId::from(9)])).await;
    sleep(Duration::from_millis(100)).await;

    // --- Second transition: Go back to background mode ---
    engine.fast_init_not_detected().await;
    sleep(Duration::from_millis(100)).await;

    // --- First transition: Advance time and trigger foreground mode ---
    advance(
        Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS)
            + Duration::from_secs(1),
    )
    .await;

    engine.fast_init_detected(HashSet::from([ServiceId::from(9)])).await;
    sleep(Duration::from_millis(100)).await;

    // --- Third transition: Trigger foreground again without advancing time ---
    advance(Duration::from_secs(1)).await;
    engine.fast_init_detected(HashSet::from([ServiceId::from(9)])).await;
    sleep(Duration::from_millis(100)).await;

    // Assert: Mock expectations are verified on drop.
}

#[tokio::test(start_paused = true)]
async fn credential_invalidation_triggers_rebroadcast() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);

    // Override the default `encode` mock to produce unique advertisements on each call.
    // This ensures that when `local_identity_changed` is handled, the resulting
    // `BroadcastRequests` are different, triggering an update.
    let call_count = Arc::new(Mutex::new(0_u8));
    harness.identity_codec.expect_encode_with_visibility().returning(move |req| {
        let mut count = call_count.lock().unwrap();
        *count = count.wrapping_add(1);
        let count_val = *count;

        match req {
            EncodingRequest::V0 { .. } => {
                let mut adv = AdvertisementServiceData { data: PRIVATE_V0_ADV.to_vec() };
                adv.data.push(count_val);
                Ok(adv)
            }
            EncodingRequest::V1 { .. } => {
                let mut adv = AdvertisementServiceData { data: PRIVATE_V1_ADV.to_vec() };
                adv.data.push(count_val);
                Ok(adv)
            }
            _ => Ok(AdvertisementServiceData { data: vec![0, 0, 0] }),
        }
    });

    let notify = Arc::new(Notify::new());
    let notified = notify.clone();
    harness.identity_codec.expect_broadcast_credentials_changed().times(1).returning(move || {
        let notified = notified.clone();
        Box::pin(async move {
            // Block until notified to simulate waiting for credentials to change.
            tokio::runtime::Handle::current().block_on(notified.notified());
            Ok(VisibilityScope::Contact { provider: None })
        })
    });

    let mut seq = mockall::Sequence::new();

    // --- Initial Setup ---
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    harness
        .medium_manager
        .expect_update_connection_server()
        .times(1)
        .in_sequence(&mut seq)
        .returning(|server_configs| {
            Box::pin(async {
                Ok(server_configs
                    .into_iter()
                    .map(|(id, config)| {
                        (
                            id,
                            match config {
                                (_, ConnectionServerType::L2cap) => {
                                    ConnectionServerInfo::L2cap { psm: 123 }
                                }
                                (_, ConnectionServerType::Udp) => {
                                    ConnectionServerInfo::Udp { server_port: 1234 }
                                }
                                _ => unreachable!(),
                            },
                        )
                    })
                    .collect())
            })
        });

    // 1. Initial broadcast and re-broadcast after invalidation.
    harness
        .medium_manager
        .expect_update_broadcast()
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // --- Re-broadcast after invalidation ---
    // 2. Second broadcast. This will only be called if the new advertisements are different
    // from the old ones, which our custom `encode` mock ensures.
    harness
        .medium_manager
        .expect_update_broadcast()
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::SelfScope { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    sleep(Duration::from_millis(100)).await;
    engine.set_request(request).await.unwrap();
    sleep(Duration::from_millis(100)).await;

    // Now, simulate a credential invalidation event.
    notify.notify_one();
    sleep(Duration::from_millis(100)).await;

    // Assert: Mock expectations are verified on drop.
}

#[tokio::test(start_paused = true)]
#[cfg(all(feature = "encrypted_identity", not(feature = "apple")))]
async fn fast_init_detection_upgrades_to_foreground_broadcast() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);
    let mut seq = mockall::Sequence::new();

    // --- Initial Setup (Background mode) ---
    let expected_servers = HashMap::from([
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
            (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        ),
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::Udp),
            (CommunicationProtocol::Unified, ConnectionServerType::Udp),
        ),
    ]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers.clone()))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|reqs| {
            let server_configs = create_default_server_config(reqs);
            Box::pin(async { Ok(server_configs) })
        });
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && is_expected_low_priority_broadcast(
                    reqs,
                    PRIVATE_V0_ADV.clone(),
                    PRIVATE_V1_ADV.clone(),
                )
        })
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // --- Upgrade Expectations (Foreground mode) ---
    // 1. Broadcasts are updated to high-power.
    harness
        .medium_manager
        .expect_update_broadcast()
        .with(eq(BroadcastPriority::Low), eq(vec![]))
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            let mediums: HashSet<_> = reqs.iter().map(|r| r.medium).collect();
            let expected_mediums = HashSet::from([
                BroadcastMedium::BleLegacy,
                BroadcastMedium::BleExtended,
                BroadcastMedium::Mdns,
                BroadcastMedium::WifiAware,
            ]);
            // In foreground mode, priority should be High and more mediums are used.
            *priority == BroadcastPriority::High && mediums == expected_mediums
        })
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::SelfScope { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    // Allow time for the engine's background tasks to process the initial state.
    sleep(Duration::from_millis(100)).await;

    // Set the initial request
    engine.set_request(request).await.unwrap();
    sleep(Duration::from_millis(100)).await;

    // Now, simulate a fast init detection for the service ID we are broadcasting.
    engine.fast_init_detected(HashSet::from([ServiceId::from(9)])).await;

    // Allow time for the state change to be processed
    sleep(Duration::from_millis(100)).await;

    // Assert: Mock expectations are verified on drop.
}

#[tokio::test(start_paused = true)]
#[cfg(all(feature = "encrypted_identity", not(feature = "apple")))]
async fn stopping_broadcast_triggers_instant_on_lost() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);

    let mut seq = mockall::Sequence::new();

    // --- Initial Setup (Background mode) ---
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    let expected_servers = HashMap::from([
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::L2cap),
            (CommunicationProtocol::Unified, ConnectionServerType::L2cap),
        ),
        (
            server_id(CommunicationProtocol::Unified, ConnectionServerType::Udp),
            (CommunicationProtocol::Unified, ConnectionServerType::Udp),
        ),
    ]);
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(expected_servers))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|reqs| {
            let server_configs = create_default_server_config(reqs);
            Box::pin(async { Ok(server_configs) })
        });
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && is_expected_low_priority_broadcast(
                    reqs,
                    PRIVATE_V0_ADV.clone(),
                    PRIVATE_V1_ADV.clone(),
                )
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // --- Stop Expectations (On-Lost) ---
    // 1. Servers are stopped.
    harness
        .medium_manager
        .expect_update_connection_server()
        .with(eq(HashMap::new()))
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| Box::pin(async { Ok(HashMap::new()) }));

    // 2. Broadcasts are updated to on-lost ads.
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::Low
                && is_expected_low_priority_broadcast_no_server_info(
                    reqs,
                    INSTANT_ON_LOST_V0_ADV.clone(),
                    INSTANT_ON_LOST_V1_ADV.clone(),
                )
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    // Act
    let request = BroadcastEngineRequest {
        services: HashMap::from([(
            VisibilityScope::SelfScope { provider: None },
            BroadcastEngineRequestPerIdentity {
                services: HashSet::from([ServiceId::from(9)]),
                data_elements: Default::default(),
            },
        )]),

        device_capabilities: Default::default(),
    };

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );

    sleep(Duration::from_millis(100)).await;
    engine.set_request(request).await.unwrap();

    // Now, stop the broadcast by setting an empty request
    sleep(Duration::from_millis(100)).await;
    engine.set_request(Default::default()).await.unwrap();

    // Assert: Mock expectations are verified on drop.
}

#[tokio::test(start_paused = true)]
async fn enable_fast_init_adv_sends_advertisement() {
    // Arrange
    let mut harness = setup(ScreenState::Unlocked, false);

    let mut seq = mockall::Sequence::new();
    // --- Initial Setup (Background mode) ---
    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| *priority == BroadcastPriority::Low && reqs.is_empty())
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    harness
        .medium_manager
        .expect_update_broadcast()
        .withf(|priority, reqs| {
            *priority == BroadcastPriority::High
                && reqs.iter().any(|req| *req.content == *FAST_INIT_ADV)
        })
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Box::pin(async { Ok(()) }));

    let engine = BroadcastEngineImpl::new(
        Arc::new(harness.identity_codec),
        Arc::new(harness.medium_manager),
        Arc::new(harness.system_state_provider),
    );
    let engine: Arc<dyn FastInitAdv> = Arc::new(engine);

    sleep(Duration::from_millis(100)).await;

    // Act
    engine
        .set_fast_init_adv(
            HashSet::from([ServiceId::from(9)]),
            DiscoveryType::Ambient,
            HashSet::new(),
        )
        .await;

    // Assert
    sleep(Duration::from_millis(100)).await;
}
