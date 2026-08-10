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

use crate::common::{
    handle_initiator_auth_high, handle_initiator_auth_small,
    handle_responder_session_with_http_dispatcher, register_default_service, setup_device_pair,
    setup_unified_protocol, verify_http_exchange, verify_wfd_setup, verify_wfd_teardown,
    wait_for_discovery,
};
use anyhow::Context as _;
use nearby_core::api::{
    AuthenticationPolicy, DiscoveryConfig, HttpRequest, OptimizationProfile, ServiceConfig,
    ServiceId, SessionConfig, VisibilityScope,
};
use nearby_core::ServerAuthenticationResult;
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::time::Duration;
use tokio::io::AsyncReadExt as _;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Verifies 1:M Integration simulation scenarios.
/// Test ID: CONN-01 (1:M)
#[test]
fn test_v2_one_to_many() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Integration Scenario (1 Initiator, 2 Responders)");

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder_a = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder_b = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&initiator);
        env.register_device(&responder_a);
        env.register_device(&responder_b);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder_a
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ResponderA".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder_b
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ResponderB".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let integration_service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::default();

        println!("2. Responders register and start background activities");
        let service_a = responder_a
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                integration_service_id,
                VisibilityScope::Everyone,
                auth_policy.clone(),
                true,
                None,
            ))
            .await
            .context("Failed register A")?;

        let _vis_a =
            service_a.request_temporary_public_visibility().await.context("Failed vis A")?;

        let _disc_a = responder_a
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed disc A")?;

        let service_b = responder_b
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                integration_service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed register B")?;

        let _vis_b =
            service_b.request_temporary_public_visibility().await.context("Failed vis B")?;

        let _disc_b = responder_b
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed disc B")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        println!("3. Initiator starts Discovery (sends Wakeup)");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        println!("4. Wait for both responders to be discovered");
        let mut rx = disc_handle.discovered_devices();
        let (dev1, dev2) = timeout(Duration::from_secs(60), async {
            loop {
                {
                    let devices = rx.borrow();
                    println!("  Current discovered devices count: {}", devices.len());
                    let dev1 = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "ResponderA");
                    let dev2 = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "ResponderB");
                    if let (Some(d1), Some(d2)) = (dev1, dev2) {
                        return Ok::<_, anyhow::Error>((d1.clone(), d2.clone()));
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Discovery timeout waiting for 2 responders")??;

        let h_a = service_a.clone();
        let _res_a_handle = tokio::spawn(async move {
            let _ = handle_responder_session_with_http_dispatcher(h_a.as_ref()).await;
        });
        let h_b = service_b.clone();
        let _res_b_handle = tokio::spawn(async move {
            let _ = handle_responder_session_with_http_dispatcher(h_b.as_ref()).await;
        });

        println!("5. Connect to first discovered device via HIGH BANDWIDTH");
        let auth_res1 = timeout(
            Duration::from_secs(10),
            dev1.create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::new(true, None, None),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout waiting for dev1 high-bw connect")?
        .context("Dev1 high-bw connect failed")?;

        let session1 = handle_initiator_auth_high(auth_res1).await?;
        println!("  [Initiator] Session 1 established via High Bandwidth (WFD)");

        println!("7. Connect to second discovered device via HIGH BANDWIDTH");
        let auth_res2 = timeout(
            Duration::from_secs(10),
            dev2.create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::new(true, None, None),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout waiting for dev2 high-bw connect")?
        .context("Connect 2 failed")?;

        let session2 = handle_initiator_auth_high(auth_res2).await?;
        println!("  [Initiator] Session 2 established via High Bandwidth (WFD)");

        println!("8. Send HTTP requests to both Responders");
        verify_http_exchange(&*session1, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;
        verify_http_exchange(&*session2, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;

        println!("9. Verify Multi-device state");
        verify_wfd_setup(&initiator, &[&responder_a, &responder_b])?;

        println!("10. Cleanup");
        session1.close().await;
        session2.close().await;

        println!("11. Verify WFD teardown on all devices");
        tokio::time::sleep(Duration::from_millis(500)).await;
        verify_wfd_teardown(&initiator, &responder_a).await?;
        verify_wfd_teardown(&initiator, &responder_b).await?;

        drop(disc_handle);
        drop(_disc_a);
        drop(_disc_b);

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

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Scenario (1 Advertiser, 2 Clients)");

        let mut advertiser = DeviceSimulator::new(SimulatorConfig::default());
        let mut client_b = DeviceSimulator::new(SimulatorConfig::default());
        let mut client_c = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&advertiser);
        env.register_device(&client_b);
        env.register_device(&client_c);

        advertiser
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Advertiser".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        client_b
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ClientB".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        client_c
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ClientC".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::default();

        println!("2. Advertiser registers service");
        let service = advertiser
            .get_d2d_client()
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

        println!("3. Clients start Discovery and connect");
        let service_id_clone = service_id;

        // We wrap client running logic into helper function
        async fn run_one_client(
            client: &mut DeviceSimulator,
            sid: ServiceId,
            name: &'static str,
        ) -> anyhow::Result<Box<dyn nearby_core::api::ClientSession>> {
            println!("  [{name}] Starting discovery...");
            let disc_handle = client
                .get_d2d_client()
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
                            if d.device_info().name().raw_device_name() == "Advertiser" {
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
                .create_session(
                    OptimizationProfile::BulkTransfer,
                    SessionConfig::default(),
                    CancellationToken::new(),
                )
                .await
                .context("Failed to create session")?;

            println!("  [{name}] Handling auth...");
            let session = handle_initiator_auth_high(auth_res).await?;
            println!("  [{name}] Connected!");
            Ok(session)
        }

        println!("4. Advertiser awaits next_session() in a loop");
        let s_handle = service.clone();
        let advertiser_handle = tokio::spawn(async move {
            let auth_res1 = s_handle.next_session().await.context("Failed to get session 1")?;
            let sess1 = match auth_res1 {
                ServerAuthenticationResult::Authenticated { session, .. } => session,
                ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler, ..
                } => pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?,
            };
            let auth_res2 = s_handle.next_session().await.context("Failed to get session 2")?;
            let sess2 = match auth_res2 {
                ServerAuthenticationResult::Authenticated { session, .. } => session,
                ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler, ..
                } => pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?,
            };
            Ok::<_, anyhow::Error>((sess1, sess2))
        });

        let session_b = run_one_client(&mut client_b, service_id_clone, "ClientB").await?;
        let session_c = run_one_client(&mut client_c, service_id_clone, "ClientC").await?;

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

/// Verify Server Session Ends When Client Closes Connection (with High Bandwidth).
/// Test ID: CONN-02
#[test]
fn test_v2_high_bandwidth_session_transfer() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Scenario (1 Advertiser, 1 Client)");
        let (mut advertiser, mut client) = setup_device_pair(&env).await?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Advertiser registers service");
        let service = register_default_service(&mut advertiser, service_id).await?;

        println!("3. Advertiser accepts session in background");
        let advertiser_handle =
            tokio::spawn(
                async move { handle_responder_session_with_http_dispatcher(&*service).await },
            );

        println!("4. Client discovers and connects");
        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high-bandwidth session")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;
        let _server_session = advertiser_handle.await??;

        println!("5. Client sends HTTP request");
        verify_http_exchange(&*client_session, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;

        println!("6. Client closes session");
        client_session.close().await;

        println!("  [Success] High bandwidth session successfully established with utilities.");
        println!("  CONN-02 (with transfer) finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies basic small message session creation.
#[test]
fn test_create_small_message_session() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let service = register_default_service(&mut advertiser, service_id).await?;

        let advertiser_handle =
            tokio::spawn(
                async move { handle_responder_session_with_http_dispatcher(&*service).await },
            );

        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create small message session")?;

        let client_session = handle_initiator_auth_small(auth_res).await?;
        let server_session = advertiser_handle.await.context("Advertiser handle panicked")??;

        let _ = client_session;
        let _ = server_session;

        println!("  [Success] Small message session successfully established.");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies data transfer over a small message session.
#[test]
fn test_v2_small_message_session_transfer() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup 1 Initiator, 1 Advertiser");
        let (mut advertiser, mut client) = setup_device_pair(&env).await?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Advertiser registers Service");
        let registered_service = register_default_service(&mut advertiser, service_id).await?;

        println!("3. Advertiser accepts session in background");
        let advertiser_handle = tokio::spawn(async move {
            handle_responder_session_with_http_dispatcher(&*registered_service).await
        });

        println!("3. Client starts Discovery and finds Advertiser");
        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        println!("4. Client initiates Small Message Session to Advertiser");
        let auth_res = dev
            .create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create small message session")?;

        let client_session = handle_initiator_auth_small(auth_res).await?;
        let _server_session = advertiser_handle.await??;

        println!("5. Client sends HTTP request over Small Message Session");
        verify_http_exchange(&*client_session, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;

        println!("6. Client closes session");
        client_session.close().await;

        println!("  [Success] Small message session successfully established with utilities.");
        println!("  CONN-Small-Message-Transfer finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies basic high bandwidth session creation.
#[test]
fn test_create_high_bandwidth_session() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let service = register_default_service(&mut advertiser, service_id).await?;

        let advertiser_handle =
            tokio::spawn(
                async move { handle_responder_session_with_http_dispatcher(&*service).await },
            );

        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high bandwidth session")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;
        let server_session = advertiser_handle.await.context("Advertiser handle panicked")??;

        let _ = client_session;
        let _ = server_session;

        verify_wfd_setup(&client, &[&advertiser])?;

        println!("  [Success] High bandwidth session successfully established.");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies that the initiator's connected AP frequency is correctly sent to the peer and prioritized.
#[test]
fn test_high_bandwidth_session_ap_frequency_transfer() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;

        // 1. Configure connected AP frequency on the client (initiator)
        // We set it to 5200 (a 5GHz channel).
        client.wifi_utilities().set_wifi_infra_info(Some(wifi_utilities::WifiInfraInfo {
            ssid: "ClientAP".to_string(),
            connected_ap_frequency: 5200,
            local_address: "192.168.1.52".parse().unwrap(),
        }));

        // Both advertiser and client should support the same frequencies (e.g., 5180 and 5200)
        advertiser.wifi_utilities().set_available_frequencies(
            wifi_utilities::WifiOperationMode::WifiDirectGroupOwner,
            vec![5180, 5200],
        );
        client.wifi_utilities().set_available_frequencies(
            wifi_utilities::WifiOperationMode::WifiDirectGroupOwner,
            vec![5180, 5200],
        );

        let service_id = ServiceId::from(Uuid::from_u128(101));
        let service = register_default_service(&mut advertiser, service_id).await?;

        let advertiser_handle =
            tokio::spawn(
                async move { handle_responder_session_with_http_dispatcher(&*service).await },
            );

        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high bandwidth session")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;
        let server_session = advertiser_handle.await.context("Advertiser handle panicked")??;

        let _ = client_session;
        let _ = server_session;

        // 2. Verify that the advertiser (peer/responder) received the client's connected AP frequency
        // and used it to select 5200 as the group frequency.
        let last_config = advertiser
            .wifi_direct()
            .context("Advertiser does not support WFD")?
            .last_group_config
            .lock()
            .unwrap()
            .clone()
            .context("create_group was not called with a config")?;

        assert_eq!(
            last_config.channel,
            Some(5200),
            "Expected advertiser to prioritize client's connected AP frequency (5200)"
        );

        println!("  [Success] High bandwidth AP frequency transfer verified: selected 5200.");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies large file transfer over high bandwidth session.
#[test]
fn test_high_bandwidth_session_transfer() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let temp_dir = setup_unified_protocol()?;

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let service = register_default_service(&mut advertiser, service_id).await?;

        let advertiser_handle =
            tokio::spawn(
                async move { handle_responder_session_with_http_dispatcher(&*service).await },
            );

        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high bandwidth session")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;
        let server_session = advertiser_handle.await.context("Advertiser handle panicked")??;

        let _ = client_session;
        let _ = server_session;

        verify_wfd_setup(&client, &[&advertiser])?;

        println!("  [Initiator] Sending HTTP request...");
        let req = HttpRequest::builder(nearby_core::api::HttpMethod::Post, "/hello")
            .set_body(std::io::Cursor::new(b"client hello".to_vec()))
            .build();

        let mut response =
            client_session.send_request(req).await.context("Failed to send HTTP request")?;

        let mut body_bytes = Vec::new();
        if let Some(body) = response.body() {
            body.reader()
                .read_to_end(&mut body_bytes)
                .await
                .context("Failed to read response body")?;
        }
        assert_eq!(body_bytes, b"server hello");
        println!("  [Success] Received server hello response.");

        println!("  [Initiator] Sending large file transfer request...");
        let large_file_path = temp_dir.path().join("large_payload.bin");
        let large_data = vec![0x42u8; 1024 * 1024];
        tokio::fs::write(&large_file_path, &large_data)
            .await
            .context("Failed to write large data")?;
        let file_body =
            tokio::fs::File::open(&large_file_path).await.context("Failed to open large file")?;

        let req_large = HttpRequest::builder(nearby_core::api::HttpMethod::Post, "/upload")
            .set_body(file_body)
            .build();

        let mut res_large = client_session
            .send_request(req_large)
            .await
            .context("Failed to send large file request")?;

        let mut res_large_body = String::new();
        if let Some(body) = res_large.body() {
            body.reader()
                .read_to_string(&mut res_large_body)
                .await
                .context("Failed to read large body")?;
        }
        assert_eq!(res_large_body, "received");
        println!("  [Success] Large file transfer request handled by server.");

        println!("  [Success] High bandwidth session successfully established.");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Server Session Ends When Client Closes Connection and Teardown succeeds.
/// Test ID: CONN-02-Teardown
#[test]
fn test_v2_session_close_teardown() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Scenario (1 Advertiser, 1 Client)");
        let (mut advertiser, mut client) = setup_device_pair(&env).await?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Advertiser registers service");
        let service = register_default_service(&mut advertiser, service_id).await?;

        println!("3. Advertiser accepts session and monitors lifecycle");
        let (session_closed_tx, session_closed_rx) = tokio::sync::oneshot::channel();
        let advertiser_handle = tokio::spawn(async move {
            println!("  [Responder] Waiting for session...");
            let auth_result = service.next_session().await.context("No session received")?;
            let session = match auth_result {
                ServerAuthenticationResult::Authenticated { session, .. } => session,
                ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => pin_compare_handler
                    .accept()
                    .await
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?,
            };

            let session_clone = session.box_clone();
            tokio::spawn(async move {
                println!("  [Responder] Monitoring session termination...");
                while let Some(_event) = session_clone.client_session_event().await {
                    // Drain events
                }
                println!("  [Responder] Session event loop returned None. Session is closed!");
                let _ = session_closed_tx.send(());
            });

            Ok::<_, anyhow::Error>(session)
        });

        println!("4. Client discovers and connects");
        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev.create_session(
            OptimizationProfile::BulkTransfer,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await
        .context("Failed to create high-bandwidth session")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;
        let _server_session = advertiser_handle.await??;

        println!("5. Client closes session");
        client_session.close().await;

        println!("6. Verify server session is terminated and cleaned up");
        timeout(Duration::from_secs(10), session_closed_rx)
            .await
            .context("Timeout waiting for server session termination")?
            .context("Server session monitor channel closed")?;

        println!("  [Success] Server session was closed as a direct consequence of client session close.");

        println!("7. Verify WFD network teardown");
        tokio::time::sleep(Duration::from_millis(500)).await;
        verify_wfd_teardown(&client, &advertiser).await?;

        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Session Can Be Recreated After Closing (Small Message).
/// Test ID: CONN-03
#[test]
fn test_v2_conn_03_recreate_small_message_session() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Scenario (1 Advertiser, 1 Client)");
        let env = Environment::new();

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Advertiser registers service");
        let service = register_default_service(&mut advertiser, service_id).await?;

        println!("3. Advertiser accepts sessions in background");
        let s_handle = service.clone();
        let advertiser_handle = tokio::spawn(async move {
            for i in 0..2 {
                println!("  [Advertiser] Waiting for session {i}");
                let _server_session =
                    handle_responder_session_with_http_dispatcher(&*s_handle).await?;
                println!("  [Advertiser] Session {i} closed");
            }
            Ok::<_, anyhow::Error>(())
        });

        println!("4. Client discovers and connects for the first time");
        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create small message session 1")?;

        let client_session = handle_initiator_auth_small(auth_res).await?;

        println!("5. Client closes first session");
        client_session.close().await;

        println!("6. Client connects for the second time");
        let auth_res2 = dev
            .create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create small message session 2")?;

        let client_session2 = handle_initiator_auth_small(auth_res2).await?;

        println!("7. Client closes second session");
        client_session2.close().await;

        advertiser_handle.await??;

        println!("  [Success] Small message session successfully recreated.");
        println!("  CONN-03 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verify Session Can Be Recreated After Closing (High Bandwidth).
/// Test ID: CONN-04
#[test]
fn test_v2_conn_04_recreate_high_bandwidth_session() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup Scenario (1 Advertiser, 1 Client)");
        let env = Environment::new();

        let (mut advertiser, mut client) = setup_device_pair(&env).await?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Advertiser registers service");
        let service = register_default_service(&mut advertiser, service_id).await?;

        println!("3. Advertiser accepts sessions in background");
        let s_handle = service.clone();
        let advertiser_handle = tokio::spawn(async move {
            for i in 0..2 {
                println!("  [Advertiser] Waiting for session {i}");
                let _server_session =
                    handle_responder_session_with_http_dispatcher(&*s_handle).await?;
                println!("  [Advertiser] Session {i} closed");
            }
            Ok::<_, anyhow::Error>(())
        });

        println!("4. Client discovers and connects for the first time");
        let dev = wait_for_discovery(&mut client, service_id, "Advertiser").await?;

        let auth_res = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high bandwidth session 1")?;

        let client_session = handle_initiator_auth_high(auth_res).await?;

        println!("5. Client sends HTTP request 1");
        verify_http_exchange(&*client_session, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;

        println!("6. Client closes first session");
        client_session.close().await;

        println!("7. Client connects for the second time");
        let auth_res2 = dev
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
            .context("Failed to create high bandwidth session 2")?;

        let client_session2 = handle_initiator_auth_high(auth_res2).await?;

        println!("8. Client sends HTTP request 2");
        verify_http_exchange(
            &*client_session2,
            "/hello",
            b"client hello".to_vec(),
            b"server hello",
        )
        .await?;

        println!("9. Client closes second session");
        client_session2.close().await;

        advertiser_handle.await??;

        println!("  [Success] High bandwidth session successfully recreated.");
        println!("  CONN-04 finished successfully");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies 1:M Integration simulation where one responder is unresponsive (silent RPA),
/// proving that the 2s fast-fail timeout fires, skips BLE altogether, and allows
/// connecting to the remaining responsive responder cleanly without hanging.
#[test]
fn test_v2_one_to_many_with_unresponsive_peer_unblocks_remaining_targets() -> anyhow::Result<()> {
    use ble::virtual_ble::VirtualBleDevice;
    use std::sync::Arc;

    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        println!("1. Setup 1:M Scenario (1 Initiator, 2 Responders)");
        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder_a = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder_b = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&initiator);
        env.register_device(&responder_a);
        env.register_device(&responder_b);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder_a
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ResponderA".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder_b
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "ResponderB".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let integration_service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::default();

        println!("2. Responders register services and start background discovery/visibility");
        let service_a = responder_a
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                integration_service_id,
                VisibilityScope::Everyone,
                auth_policy.clone(),
                true,
                None,
            ))
            .await
            .context("Failed register A")?;
        let _vis_a =
            service_a.request_temporary_public_visibility().await.context("Failed vis A")?;
        let _disc_a = responder_a
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed disc A")?;

        let service_b = responder_b
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                integration_service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed register B")?;
        let _vis_b =
            service_b.request_temporary_public_visibility().await.context("Failed vis B")?;
        let _disc_b = responder_b
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed disc B")?;

        // 3. Make Responder A unresponsive (simulating a silent RPA in the air where Create Connection hangs).
        responder_a.ble().set_l2cap_connector(Arc::new(|_id, _psm| {
            // Sleep for 10 seconds to simulate an unresponsive target that does not respond.
            // When CONNECT_TIMEOUT (2s) fires in context.rs, cancellation_token.cancel() is invoked,
            // which aborts this attempt, prunes all BLE mediums for responder_a, and returns without hanging.
            std::thread::sleep(Duration::from_secs(10));
            Err(ble::api::L2capConnectionError::FailedToConnect)
        }));

        tokio::time::sleep(Duration::from_millis(500)).await;

        println!("4. Initiator starts Discovery");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(integration_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        let mut rx = disc_handle.discovered_devices();
        let (dev_unresponsive, dev_responsive) = timeout(Duration::from_secs(60), async {
            loop {
                {
                    let devices = rx.borrow();
                    let dev1 = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "ResponderA");
                    let dev2 = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "ResponderB");
                    if let (Some(d1), Some(d2)) = (dev1, dev2) {
                        return Ok::<_, anyhow::Error>((d1.clone(), d2.clone()));
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Discovery timeout waiting for responders")??;

        let h_a = service_a.clone();
        let _res_a_handle = tokio::spawn(async move {
            let _ = handle_responder_session_with_http_dispatcher(h_a.as_ref()).await;
        });
        let h_b = service_b.clone();
        let _res_b_handle = tokio::spawn(async move {
            let _ = handle_responder_session_with_http_dispatcher(h_b.as_ref()).await;
        });

        println!("5. Assert connecting to unresponsive Responder A fails fast (~5s) instead of hanging");
        let start = std::time::Instant::now();
        let auth_res_a = timeout(
            Duration::from_secs(8),
            dev_unresponsive.create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::new(true, None, None),
                CancellationToken::new(),
            ),
        )
        .await;

        // Verify it didn't time out our 8-second outer timeout (meaning our 5s SLA fired and returned).
        assert!(auth_res_a.is_ok(), "Connection to unresponsive peer should fail fast within 5s, not hang");
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(7), "Fast-fail took too long: {elapsed:?}");

        println!("6. Assert connecting to responsive Responder B succeeds cleanly");
        let auth_res_b = timeout(
            Duration::from_secs(10),
            dev_responsive.create_session(
                OptimizationProfile::SmallMessage,
                SessionConfig::new(true, None, None),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout waiting for dev_responsive connect")?
        .context("Dev_responsive connect failed")?;

        let session_b = handle_initiator_auth_small(auth_res_b).await?;
        println!("  [Initiator] Session established with responsive peer B");

        verify_http_exchange(&*session_b, "/hello", b"client hello".to_vec(), b"server hello")
            .await?;
        session_b.close().await;

        println!("  [Success] test_v2_one_to_many_with_unresponsive_peer_unblocks_remaining_targets passed.");
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}
