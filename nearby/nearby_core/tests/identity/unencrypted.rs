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

use crate::common::setup_unified_protocol;
use anyhow::Context as _;
use nearby_core::api::{
    AttestationProfile, AuthenticationPolicy, AuthenticationResult, DiscoveryConfig,
    OptimizationProfile, ServiceConfig, ServiceId, SessionConfig, VisibilityScope,
};
use nearby_core::ServerAuthenticationResult;
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Verify Connection Succeeds After Both Users Accept PIN.
/// Test ID: AUTH-02
#[test]
fn test_v2_auth_02_pin_accept() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        println!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Advertiser)");
        let mut advertiser = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&advertiser);

        advertiser
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Advertiser".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let auth_policy = AuthenticationPolicy::new(
            true,
            false, // Forces PIN
            AttestationProfile::None,
            Vec::new(),
        );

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

        println!("3. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        });

        println!("4. Client discovers and connects");
        let mut client = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&client);

        client
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Client".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let disc_handle = client
            .get_d2d_client()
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
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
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
            ServerAuthenticationResult::Authenticated { .. } => {
                anyhow::bail!("Expected PIN comparison required on server")
            }
            ServerAuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
        };

        println!("6. Assert PIN codes match and client_session_id is propagated");
        assert_eq!(client_handler.pin_code(), server_handler.pin_code());
        println!("  PIN codes match: {}", client_handler.pin_code());
        assert!(!client_handler.client_session_id().0.is_empty());
        assert!(!server_handler.client_session_id().0.is_empty());
        assert_eq!(client_handler.client_session_id(), server_handler.client_session_id());
        let expected_session_id = client_handler.client_session_id().clone();

        println!("7. Accept PIN on both sides");
        let (client_session, server_session) =
            tokio::try_join!(client_handler.accept(), server_handler.accept())
                .context("Failed to accept PIN on both sides")?;

        println!("8. Verify sessions established and client_session_id matches");
        assert_eq!(client_session.client_session_id(), &expected_session_id);
        assert_eq!(server_session.client_session_id(), &expected_session_id);
        assert_eq!(client_session.client_session_id(), server_session.client_session_id());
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

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        println!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Advertiser)");
        let mut advertiser = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&advertiser);

        advertiser
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Advertiser".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let auth_policy = AuthenticationPolicy::new(
            true,
            false, // Forces PIN
            AttestationProfile::None,
            Vec::new(),
        );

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

        println!("3. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        });

        println!("4. Client discovers and connects");
        let mut client = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&client);

        client
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Client".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let disc_handle = client
            .get_d2d_client()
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
            .create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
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
            ServerAuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                pin_compare_handler
            }
            _ => anyhow::bail!("Expected PIN comparison required on server"),
        };

        println!("6. Client rejects PIN");
        client_handler.reject().await;

        println!("7. Server accepts PIN and verifies it fails/aborts");
        let server_session_res = server_handler.accept().await;
        match server_session_res {
            Ok(session) => {
                println!("  Server obtained session, verifying it is disconnected...");
                let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();
                let session_clone = session.box_clone();
                tokio::spawn(async move {
                    while let Some(_event) = session_clone.client_session_event().await {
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
