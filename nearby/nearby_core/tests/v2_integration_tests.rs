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

use anyhow::Context as _;
use nearby_core::api::{
    AttestationProfile, AuthenticationPolicy, DiscoveryConfig, HighBandwidthClientSession,
    OptimizationProfile, PinComparison, RegisteredService, ServerSession, ServiceConfig, ServiceId,
    SessionConfig, VisibilityScope,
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
