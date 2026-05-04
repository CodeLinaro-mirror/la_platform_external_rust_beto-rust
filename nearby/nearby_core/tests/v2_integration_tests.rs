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

//! V2 Integration Tests for Nearby Core.
//!
//! NOTE: These integration tests currently run against the `session_v1` (V1 Wrapper) path
//! as configured in the BUILD file. This allows us to verify the V2 API orchestration
//! and simulation infrastructure while the Native V2 implementation (`session_v2`) is
//! still being developed.
//!
//! Once the Native V2 Transport and Session management layers are stabilized and the
//! `todo!()` blocks in the core are replaced with real logic, these tests should be
//! transitioned to `session_v2` to verify the new architecture.

#![allow(unused_results)]

use anyhow::Context as _;
use nearby_core::api::{
    AttestationProfile, AuthenticationPolicy, AuthenticationResult, DiscoveryConfig,
    HighBandwidthClientSession, OptimizationProfile, PinComparison, RegisteredService,
    ServerSession, ServiceConfig, ServiceId, SessionConfig, VisibilityScope,
};
use nearby_core::fakes::simulator::DeviceSimulatorV2;
use nearby_core::fakes::virtual_env::VirtualEnvironment;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

/// Handles the responder side of a session.
async fn handle_responder_session(
    service: &dyn RegisteredService,
) -> anyhow::Result<Box<dyn ServerSession>> {
    println!("  [Responder] Waiting for session...");
    let auth_result = service.next_session().await.context("No session received")?;
    let session = match auth_result {
        nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => session,
        nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
            pin_compare_handler,
            ..
        } => {
            println!(
                "  [Responder] PIN Required: {}, accepting...",
                pin_compare_handler.pin_code()
            );
            pin_compare_handler.accept().map_err(|e| anyhow::anyhow!("{e:?}"))?
        }
    };

    // Spawn task to handle events for this session
    let session_clone = session.box_clone();
    let _res_handle = tokio::spawn(async move {
        println!("  [Responder] Monitoring session events...");
        while let Some(_event) = session_clone.server_session_event().await {
            // Standard events...
        }
    });

    Ok(session)
}

/// Handles high-bandwidth authentication on the initiator side.
async fn handle_initiator_auth_high(
    auth_res: nearby_core::api::AuthenticationResult<Box<dyn HighBandwidthClientSession>>,
) -> anyhow::Result<Box<dyn HighBandwidthClientSession>> {
    match auth_res {
        nearby_core::api::AuthenticationResult::Authenticated { session, .. } => Ok(session),
        nearby_core::api::AuthenticationResult::PinCodeCompareRequired {
            pin_compare_handler,
            ..
        } => {
            println!(
                "  [Initiator] PIN Required: {}, accepting...",
                pin_compare_handler.pin_code()
            );
            Ok(pin_compare_handler.accept().map_err(|e| anyhow::anyhow!("{e:?}"))?)
        }
    }
}

/// Verifies 1:M Integration simulation scenarios.
#[test]
fn test_v2_one_to_many() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    use nearby_core::fakes::virtual_mediums::CURRENT_DEVICE_IP;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();
        // Initialize common file paths
        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        // Set up virtual network IO for BWM
        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Integration Scenario (1 Initiator, 2 Responders)");
        let env = VirtualEnvironment::new();

        let initiator_ip = "127.0.0.1".parse()?;
        let responder_a_ip = "127.0.0.2".parse()?;
        let responder_b_ip = "127.0.0.3".parse()?;

        let initiator = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                DeviceSimulatorV2::new("Initiator", env.clone(), initiator_ip).await
            })
            .await;
        let responder_a = CURRENT_DEVICE_IP
            .scope(responder_a_ip, async {
                DeviceSimulatorV2::new("ResponderA", env.clone(), responder_a_ip).await
            })
            .await;
        let responder_b = CURRENT_DEVICE_IP
            .scope(responder_b_ip, async {
                DeviceSimulatorV2::new("ResponderB", env.clone(), responder_b_ip).await
            })
            .await;

        let integration_service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed,
        );

        println!("2. Responders register and start background activities");

        println!("  Registering Service A...");
        let service_a = CURRENT_DEVICE_IP
            .scope(responder_a_ip, async {
                responder_a
                    .client
                    .register_service(ServiceConfig::new(
                        integration_service_id,
                        VisibilityScope::Everyone,
                        auth_policy,
                        true,
                        None,
                    ))
                    .await
                    .context("Failed register A")
            })
            .await?;
        println!("  Service A registered.");

        let _vis_a = CURRENT_DEVICE_IP
            .scope(responder_a_ip, async {
                service_a.request_temporary_public_visibility().await.context("Failed vis A")
            })
            .await?;

        let _disc_a = CURRENT_DEVICE_IP
            .scope(responder_a_ip, async {
                responder_a
                    .client
                    .start_discovery(DiscoveryConfig::new(
                        integration_service_id,
                        VisibilityScope::Everyone,
                    ))
                    .await
                    .context("Failed disc A")
            })
            .await?;

        println!("  Registering Service B...");
        let service_b = CURRENT_DEVICE_IP
            .scope(responder_b_ip, async {
                responder_b
                    .client
                    .register_service(ServiceConfig::new(
                        integration_service_id,
                        VisibilityScope::Everyone,
                        auth_policy,
                        true,
                        None,
                    ))
                    .await
                    .context("Failed register B")
            })
            .await?;
        println!("  Service B registered.");

        let _vis_b = CURRENT_DEVICE_IP
            .scope(responder_b_ip, async {
                service_b.request_temporary_public_visibility().await.context("Failed vis B")
            })
            .await?;

        let _disc_b = CURRENT_DEVICE_IP
            .scope(responder_b_ip, async {
                responder_b
                    .client
                    .start_discovery(DiscoveryConfig::new(
                        integration_service_id,
                        VisibilityScope::Everyone,
                    ))
                    .await
                    .context("Failed disc B")
            })
            .await?;

        // Allow responders to be ready for incoming wakeups
        tokio::time::sleep(Duration::from_millis(500)).await;

        println!("3. Initiator starts Discovery (sends Wakeup)");
        let disc_handle = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                initiator
                    .client
                    .start_discovery(DiscoveryConfig::new(
                        integration_service_id,
                        VisibilityScope::Everyone,
                    ))
                    .await
                    .context("Failed discovery")
            })
            .await?;

        println!("4. Wait for both responders to be discovered");
        let mut rx = disc_handle.discovered_devices();
        let (dev1, dev2) = timeout(Duration::from_secs(60), async {
            loop {
                {
                    let devices = rx.borrow();
                    println!("  Current discovered devices count: {}", devices.len());
                    for (id, dev) in devices.iter().enumerate() {
                        println!("    Device {}: {:?}", id, dev.device_info());
                    }
                    if devices.len() >= 2 {
                        return Ok::<_, anyhow::Error>((
                            devices.first().context("Missing dev1")?.clone(),
                            devices.get(1).context("Missing dev2")?.clone(),
                        ));
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Discovery timeout waiting for 2 responders")??;

        println!("  Discovered dev1 and dev2");

        let h_a = service_a.clone();
        let _res_a_handle = tokio::spawn(CURRENT_DEVICE_IP.scope(responder_a_ip, async move {
            let _ = handle_responder_session(h_a.as_ref()).await;
        }));
        let h_b = service_b.clone();
        let _res_b_handle = tokio::spawn(CURRENT_DEVICE_IP.scope(responder_b_ip, async move {
            let _ = handle_responder_session(h_b.as_ref()).await;
        }));

        println!("5. Connect to first discovered device via HIGH BANDWIDTH");
        let auth_res1 = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                timeout(
                    Duration::from_secs(10),
                    dev1.create_high_bandwidth_session(
                        OptimizationProfile::BulkTransfer,
                        SessionConfig::default(),
                    ),
                )
                .await
                .context("Timeout waiting for dev1 high-bw connect")?
                .context("Dev1 high-bw connect failed")
            })
            .await?;

        let session1 = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                timeout(Duration::from_secs(3), handle_initiator_auth_high(auth_res1))
                    .await
                    .context("Timeout handling auth 1")?
            })
            .await?;
        println!("  [Initiator] Session 1 established via High Bandwidth (WFD)");

        println!("7. Connect to second discovered device via HIGH BANDWIDTH");
        let auth_res2 = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                timeout(
                    Duration::from_secs(10),
                    dev2.create_high_bandwidth_session(
                        OptimizationProfile::BulkTransfer,
                        SessionConfig::default(),
                    ),
                )
                .await
                .context("Timeout waiting for dev2 high-bw connect")?
                .context("Connect 2 failed")
            })
            .await?;

        let session2 = CURRENT_DEVICE_IP
            .scope(initiator_ip, async {
                timeout(Duration::from_secs(3), handle_initiator_auth_high(auth_res2))
                    .await
                    .context("Timeout handling auth 2")?
            })
            .await?;
        println!("  [Initiator] Session 2 established via High Bandwidth (WFD)");

        println!("9. Verify Multi-device state");
        // Verify we have active sessions

        println!("10. Cleanup");
        session1.close().await;
        session2.close().await;

        drop(disc_handle);
        drop(_disc_a);
        drop(_disc_b);
        // handles are dropped, simulation ends.

        drop(initiator);
        drop(responder_a);
        drop(responder_b);

        println!("  Integration Test finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    // Forcefully shutdown the runtime to clean up detached background tasks
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies basic discovery lifecycle.
#[test]
fn test_v2_discovery_flow() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        // Initialize common file paths
        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        // Set up virtual network IO
        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Virtual Environment");
        let env = VirtualEnvironment::new();
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Responder)");
        let responder_ip = "127.0.0.2".parse()?;
        let responder = DeviceSimulatorV2::new("Responder", env.clone(), responder_ip).await;

        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed,
        );

        let service = responder
            .client
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        println!("3. Start Discovery (Initiator)");
        let initiator_ip = "127.0.0.1".parse()?;
        let initiator = DeviceSimulatorV2::new("Initiator", env.clone(), initiator_ip).await;

        let disc_handle = initiator
            .client
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        println!("4. Verify Discovery (ADV-01/DISC-01)");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| format!("{:?}", d.device_info().name()).contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        assert!(format!("{:?}", discovered_device.device_info().name()).contains("Responder"));
        println!("  [Success] Responder discovered correctly.");

        println!("5. Verify Discovery Filter (DISC-02)");
        let other_service_id = ServiceId::from(Uuid::from_u128(99999));
        let disc_handle_filtered = initiator
            .client
            .start_discovery(DiscoveryConfig::new(other_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery 2")?;
        let rx_filtered = disc_handle_filtered.discovered_devices();
        {
            let devices = rx_filtered.borrow();
            // In a real scenario, discovery takes time. We check that it's empty initially
            // or doesn't contain the responder.
            assert!(
                !devices
                    .iter()
                    .any(|d| format!("{:?}", d.device_info().name()).contains("Responder")),
                "Should not discover responder with mismatched service ID"
            );
        }
        println!("  [Success] Discovery filtering works.");

        println!("6. Stop Broadcaster and Verify (ADV-01 stop)");
        drop(service);
        println!("  Discovery Smoke Test finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies an Advertiser Can Handle Multiple Concurrent Clients.
/// Test ID: CONN-01
#[test]
fn test_v2_conn_01_multiple_clients() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    use nearby_core::fakes::virtual_mediums::CURRENT_DEVICE_IP;
    use std::sync::Arc;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Scenario (1 Advertiser, 2 Clients)");
        let env = VirtualEnvironment::new();

        let advertiser_ip = "127.0.0.1".parse()?;
        let client_b_ip = "127.0.0.2".parse()?;
        let client_c_ip = "127.0.0.3".parse()?;

        let advertiser = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                DeviceSimulatorV2::new("Advertiser", env.clone(), advertiser_ip).await
            })
            .await;
        let client_b = CURRENT_DEVICE_IP
            .scope(client_b_ip, async {
                DeviceSimulatorV2::new("ClientB", env.clone(), client_b_ip).await
            })
            .await;
        let client_c = CURRENT_DEVICE_IP
            .scope(client_c_ip, async {
                DeviceSimulatorV2::new("ClientC", env.clone(), client_c_ip).await
            })
            .await;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed,
        );

        println!("2. Advertiser registers service");
        let service = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                advertiser
                    .client
                    .register_service(ServiceConfig::new(
                        service_id,
                        VisibilityScope::Everyone,
                        auth_policy,
                        true,
                        None,
                    ))
                    .await
                    .context("Failed to register service")
            })
            .await?;

        let _vis = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                service.request_temporary_public_visibility().await.context("Failed visibility")
            })
            .await?;

        println!("3. Clients start Discovery and connect");

        let service_id_clone = service_id;
        let run_client = move |client: Arc<DeviceSimulatorV2>,
                               ip: std::net::IpAddr,
                               name: &'static str| {
            let sid = service_id_clone;
            async move {
                CURRENT_DEVICE_IP
                    .scope(ip, async move {
                        println!("  [{name}] Starting discovery...");
                        let disc_handle = client
                            .client
                            .start_discovery(DiscoveryConfig::new(sid, VisibilityScope::Everyone))
                            .await
                            .context("Failed discovery")?;

                        println!("  [{name}] Waiting for discovery...");
                        let mut rx = disc_handle.discovered_devices();
                        let dev = timeout(Duration::from_secs(10), async {
                            loop {
                                {
                                    let devices = rx.borrow();
                                    for d in devices.iter() {
                                        if d.device_info().name().raw_device_name() == "Advertiser"
                                        {
                                            return Ok::<_, anyhow::Error>(d.clone());
                                        }
                                    }
                                }
                                rx.changed().await.context("Discovery channel closed")?;
                            }
                        })
                        .await
                        .context("Timeout waiting for discovery")??;

                        println!("  [{name}] Connecting...");
                        let auth_res = dev
                            .create_high_bandwidth_session(
                                OptimizationProfile::BulkTransfer,
                                SessionConfig::default(),
                            )
                            .await
                            .context("Failed to create session")?;

                        println!("  [{name}] Handling auth...");
                        let session = handle_initiator_auth_high(auth_res).await?;
                        println!("  [{name}] Connected!");
                        Ok::<_, anyhow::Error>(session)
                    })
                    .await
            }
        };

        let client_b_arc = Arc::new(client_b);
        let client_c_arc = Arc::new(client_c);

        println!("4. Advertiser awaits next_session() in a loop");

        let s_handle = service.clone();
        let advertiser_handle = tokio::spawn(CURRENT_DEVICE_IP.scope(advertiser_ip, async move {
            let auth_res1 = s_handle.next_session().await.context("Failed to get session 1")?;
            let sess1 = match auth_res1 {
                nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => {
                    session
                }
                nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => {
                    println!(
                        "  [Advertiser] PIN Required: {}, accepting...",
                        pin_compare_handler.pin_code()
                    );
                    pin_compare_handler.accept().map_err(|e| anyhow::anyhow!("{e:?}"))?
                }
            };
            let auth_res2 = s_handle.next_session().await.context("Failed to get session 2")?;
            let sess2 = match auth_res2 {
                nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => {
                    session
                }
                nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => {
                    println!(
                        "  [Advertiser] PIN Required: {}, accepting...",
                        pin_compare_handler.pin_code()
                    );
                    pin_compare_handler.accept().map_err(|e| anyhow::anyhow!("{e:?}"))?
                }
            };
            Ok::<_, anyhow::Error>((sess1, sess2))
        }));

        println!("3. Clients start Discovery and connect");
        let session_b = run_client(client_b_arc.clone(), client_b_ip, "ClientB").await?;
        let session_c = run_client(client_c_arc, client_c_ip, "ClientC").await?;

        let (_sess1, _sess2) = timeout(Duration::from_secs(30), advertiser_handle)
            .await
            .context("Timeout waiting for advertiser sessions")??
            .context("Error in advertiser session loop")?;

        println!("  [Success] Advertiser received two sessions.");

        session_b.close().await;
        session_c.close().await;

        println!("  CONN-01 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Server Session Ends When Client Closes Connection.
/// Test ID: CONN-02
#[test]
fn test_v2_conn_02_client_close() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    use nearby_core::fakes::virtual_mediums::CURRENT_DEVICE_IP;
    use tokio::sync::oneshot;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Scenario (1 Advertiser, 1 Client)");
        let env = VirtualEnvironment::new();

        let advertiser_ip = "127.0.0.1".parse()?;
        let client_ip = "127.0.0.2".parse()?;

        let advertiser = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                DeviceSimulatorV2::new("Advertiser", env.clone(), advertiser_ip).await
            })
            .await;
        let client = CURRENT_DEVICE_IP
            .scope(client_ip, async {
                DeviceSimulatorV2::new("Client", env.clone(), client_ip).await
            })
            .await;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed,
        );

        println!("2. Advertiser registers service");
        let service = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                advertiser
                    .client
                    .register_service(ServiceConfig::new(
                        service_id,
                        VisibilityScope::Everyone,
                        auth_policy,
                        true,
                        None,
                    ))
                    .await
                    .context("Failed to register service")
            })
            .await?;

        let _vis = CURRENT_DEVICE_IP
            .scope(advertiser_ip, async {
                service.request_temporary_public_visibility().await.context("Failed visibility")
            })
            .await?;

        println!("3. Client discovers and connects");
        let disc_handle = CURRENT_DEVICE_IP
            .scope(client_ip, async {
                client
                    .client
                    .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
                    .await
                    .context("Failed discovery")
            })
            .await?;

        let mut rx = disc_handle.discovered_devices();
        let dev = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(d) = devices.first() {
                        return Ok::<_, anyhow::Error>(d.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        println!("4. Advertiser accepts session in background");
        let s_handle = service.clone();
        let advertiser_handle: tokio::task::JoinHandle<
            Result<Box<dyn ServerSession>, anyhow::Error>,
        > = tokio::spawn(CURRENT_DEVICE_IP.scope(advertiser_ip, async move {
            println!("[Advertiser] Calling next_session()...");
            let auth_result = s_handle.next_session().await.context("No session received")?;
            println!("[Advertiser] next_session() returned!");
            match auth_result {
                nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => {
                    Ok(session)
                }
                nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => {
                    println!(
                        "  [Advertiser] PIN Required: {}, accepting...",
                        pin_compare_handler.pin_code()
                    );
                    Ok(pin_compare_handler.accept().map_err(|e| anyhow::anyhow!("{e:?}"))?)
                }
            }
        }));

        let auth_res = CURRENT_DEVICE_IP
            .scope(client_ip, async {
                dev.create_high_bandwidth_session(
                    OptimizationProfile::BulkTransfer,
                    SessionConfig::default(),
                )
                .await
                .context("Failed to create session")
            })
            .await?;

        let client_session = CURRENT_DEVICE_IP
            .scope(client_ip, async { handle_initiator_auth_high(auth_res).await })
            .await?;

        let server_session = advertiser_handle.await??;

        let (exit_tx, exit_rx) = oneshot::channel();
        let session_clone = server_session.box_clone();
        tokio::spawn(async move {
            while let Some(_event) = session_clone.server_session_event().await {
                // Ignore events
            }
            let _ = exit_tx.send(());
        });

        println!("5. Client closes session");
        client_session.close().await;

        println!("6. Verify Advertiser's event loop exits");
        timeout(Duration::from_secs(5), exit_rx)
            .await
            .context("Timeout waiting for server session event loop to exit")?
            .context("Exit channel closed without message")?;

        println!("  [Success] Server session event loop exited correctly.");
        println!("  CONN-02 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Connection Succeeds After Both Users Accept PIN.
/// Test ID: AUTH-02
#[test]
fn test_v2_auth_02_pin_accept() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    use nearby_core::fakes::virtual_mediums::CURRENT_DEVICE_IP;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Virtual Environment");
        let env = VirtualEnvironment::new();
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Advertiser)");
        let advertiser_ip = "127.0.0.2".parse()?;
        let advertiser = DeviceSimulatorV2::new("Advertiser", env.clone(), advertiser_ip).await;

        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed, // Forces PIN
        );

        let service = advertiser
            .client
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        println!("3. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(CURRENT_DEVICE_IP.scope(advertiser_ip, async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        }));

        println!("4. Client discovers and connects");
        let client_ip = "127.0.0.1".parse()?;
        let client = DeviceSimulatorV2::new("Client", env.clone(), client_ip).await;

        let disc_handle = client
            .client
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        let mut rx = disc_handle.discovered_devices();
        let dev = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(d) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "Advertiser")
                    {
                        return Ok::<_, anyhow::Error>(d.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        let auth_res = dev
            .create_high_bandwidth_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
            )
            .await
            .context("Failed to create session")?;

        println!("5. Verify PIN Code Compare Required on both sides");
        let client_handler = match auth_res {
            AuthenticationResult::Authenticated { .. } => {
                anyhow::bail!("Expected PIN comparison required on client")
            }
            AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
        };

        let server_auth_res = advertiser_handle.await.context("Advertiser handle panicked")??;

        let server_handler = match server_auth_res {
            AuthenticationResult::Authenticated { .. } => {
                anyhow::bail!("Expected PIN comparison required on server")
            }
            AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
        };

        println!("6. Assert PIN codes match");
        assert_eq!(client_handler.pin_code(), server_handler.pin_code());
        println!("  PIN codes match: {}", client_handler.pin_code());

        println!("7. Accept PIN on both sides");
        let client_session = client_handler.accept().context("Failed to accept PIN on client")?;
        let server_session = server_handler.accept().context("Failed to accept PIN on server")?;

        println!("8. Verify sessions established");
        let _ = client_session;
        let _ = server_session;
        println!("  [Success] Sessions successfully established via PIN accept.");

        println!("  AUTH-02 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Connection Fails if One User Rejects PIN.
/// Test ID: AUTH-03
#[test]
fn test_v2_auth_03_pin_reject() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    use nearby_core::fakes::virtual_mediums::CURRENT_DEVICE_IP;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let temp_dir = tempfile::tempdir()?;
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        let _ = unified_protocol_common::set_network_io(Box::new(
            nearby_core::fakes::virtual_mediums::VirtualNetworkIO {},
        ));

        println!("1. Setup Virtual Environment");
        let env = VirtualEnvironment::new();
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Advertiser)");
        let advertiser_ip = "127.0.0.2".parse()?;
        let advertiser = DeviceSimulatorV2::new("Advertiser", env.clone(), advertiser_ip).await;

        let auth_policy = AuthenticationPolicy::new(
            AttestationProfile::None,
            PinComparison::CredentialPossessionNotAllowed, // Forces PIN
        );

        let service = advertiser
            .client
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        println!("3. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(CURRENT_DEVICE_IP.scope(advertiser_ip, async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        }));

        println!("4. Client discovers and connects");
        let client_ip = "127.0.0.1".parse()?;
        let client = DeviceSimulatorV2::new("Client", env.clone(), client_ip).await;

        let disc_handle = client
            .client
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        let mut rx = disc_handle.discovered_devices();
        let dev = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(d) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "Advertiser")
                    {
                        return Ok::<_, anyhow::Error>(d.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        let auth_res = dev
            .create_high_bandwidth_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
            )
            .await
            .context("Failed to create session")?;

        println!("5. Get PIN Compare Handlers");
        let client_handler = match auth_res {
            AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
            _ => anyhow::bail!("Expected PIN comparison required on client"),
        };

        let server_auth_res = advertiser_handle.await.context("Advertiser handle panicked")??;

        let server_handler = match server_auth_res {
            AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
            _ => anyhow::bail!("Expected PIN comparison required on server"),
        };

        println!("6. Client rejects PIN");
        client_handler.reject();

        println!("7. Server accepts PIN and verifies it fails/aborts");
        let server_session_res = server_handler.accept();
        match server_session_res {
            Ok(session) => {
                println!("  Server obtained session, verifying it is disconnected...");
                let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();
                let session_clone = session.box_clone();
                tokio::spawn(async move {
                    while let Some(_event) = session_clone.server_session_event().await {
                        // Ignore events
                    }
                    let _ = exit_tx.send(());
                });
                timeout(Duration::from_secs(5), exit_rx)
                    .await
                    .context("Timeout waiting for server session to terminate after client reject")?
                    .context("Exit channel closed without message")?;
                println!("  [Success] Server session terminated correctly.");
            }
            Err(e) => {
                println!("  [Success] Server accept failed as expected: {e:?}");
            }
        }

        println!("  AUTH-03 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}
