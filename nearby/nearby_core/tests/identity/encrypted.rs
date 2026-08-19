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

use crate::common::{handle_initiator_auth_high, handle_responder_session, setup_unified_protocol};
use anyhow::Context as _;
use nearby_core::api::{
    AttestationProfile, AuthenticationPolicy, AuthenticationResult, DiscoveryConfig,
    OptimizationProfile, ServiceConfig, ServiceId, SessionConfig, VisibilityScope,
};
use nearby_core::ServerAuthenticationResult;
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use identity_manager::types::IdentityProviderConfig;
use identity_provider::fake_provider::FakeIdentityProvider;
use unified_protocol_common::ProviderName;

/// Registers a FakeIdentityProvider on a simulated device to generate credentials for a scope.
pub async fn register_provider_on_device(
    device: &mut DeviceSimulator,
    scope: VisibilityScope,
) -> anyhow::Result<Arc<FakeIdentityProvider>> {
    let provider_name = ProviderName("com.google".to_string());
    let provider = Arc::new(FakeIdentityProvider::new());
    device.get_identity_manager_client().register_identity_provider(
        Box::new((*provider).clone()),
        IdentityProviderConfig {
            provider_name: provider_name.clone(),
            visibility_scopes: vec![scope],
        },
    );
    let start = std::time::Instant::now();
    while provider.get_local_credentials().is_empty()
        && start.elapsed() < std::time::Duration::from_secs(5)
    {
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
    if provider.get_local_credentials().is_empty() {
        anyhow::bail!("Timeout waiting for local credentials to be populated");
    }
    Ok(provider)
}

/// Establishes a virtual relationship between two simulators by syncing/injecting credentials.
pub async fn establish_relationship(
    advertiser: &mut DeviceSimulator,
    client: &mut DeviceSimulator,
    scope: VisibilityScope,
) -> anyhow::Result<()> {
    // Wait for asynchronous preference updates to apply unscoped metadata to the credential builders.
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let advertiser_provider = register_provider_on_device(advertiser, scope).await?;
    let client_provider = register_provider_on_device(client, scope).await?;

    let local_creds = advertiser_provider.get_local_credentials();
    let creds_for_scope = local_creds.get(&scope).context("No credentials found for scope")?;

    client_provider.inject_remote_credentials(creds_for_scope.clone()).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;
    Ok(())
}

/// Verifies that discovery and connection succeed automatically (without PIN)
/// when devices have established a "Contacts" relationship.
#[test]
fn test_encrypted_v2_discovery_and_connection_contacts_scope() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        log::info!("2. Simulating cloud credential sync (Responder -> Initiator)");
        establish_relationship(&mut responder, &mut initiator, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(777888));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responder registers service with Contacts scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Initiator starts discovery for Contacts scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed discovery")?;

        log::info!("5. Verify Initiator discovers Responder");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(15), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for encrypted discovery")??;

        log::info!("  [Success] Responder discovered successfully over encrypted Contacts scope!");

        let s_handle = service.clone();
        let _res_handle = tokio::spawn(async move {
            let _ = handle_responder_session(s_handle.as_ref()).await;
        });

        log::info!("6. Connect to discovered device via High Bandwidth");
        let auth_res = timeout(
            Duration::from_secs(10),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout waiting for connect")?
        .context("Connect failed")?;

        let session = handle_initiator_auth_high(auth_res).await?;

        log::info!("  [Success] Session established successfully without PIN!");

        session.close().await;
        drop(disc_handle);
        drop(service);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies that when a responder unregisters (stops advertising and sends On-Lost),
/// the initiator discovers it as "lost" quickly (within 1 second).
#[test]
fn test_encrypted_v2_instant_on_lost_contacts() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        log::info!("2. Simulating cloud credential sync (Responder -> Initiator)");
        establish_relationship(&mut responder, &mut initiator, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(777888));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responder registers service with Contacts scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Initiator starts discovery for Contacts scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed discovery")?;

        log::info!("5. Verify Initiator discovers Responder");
        let mut rx = disc_handle.discovered_devices();
        let _discovered_device = timeout(Duration::from_secs(15), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for encrypted discovery")??;

        log::info!("  [Success] Responder discovered successfully!");

        log::info!("6. Responder unregisters (stops advertising and sends On-Lost)");
        service.unregister().await;

        log::info!("7. Verify Responder is Lost quickly (within 1 second)");
        let lost_observed = timeout(Duration::from_secs(1), async {
            loop {
                {
                    let devices = rx.borrow();
                    if !devices
                        .iter()
                        .any(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<(), anyhow::Error>(());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await;

        assert!(lost_observed.is_ok(), "Responder should be lost quickly");
        log::info!("  [Success] Responder was lost quickly!");

        drop(disc_handle);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verify Connection Succeeds After Both Users Accept PIN with encrypted identity.
#[test]
fn test_encrypted_v2_auth_02_pin_accept() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        log::info!("2. Start Broadcaster (Advertiser)");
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
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        log::info!("3. Client setup and credential sync");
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

        log::info!("  Simulating cloud credential sync (Advertiser -> Client)");
        establish_relationship(&mut advertiser, &mut client, VisibilityScope::Contacts).await?;

        log::info!("4. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        });

        log::info!("5. Client discovers and connects");
        let disc_handle = client
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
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

        log::info!("6. Verify PIN Code Compare Required on both sides");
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

        log::info!("7. Assert PIN codes match");
        assert_eq!(client_handler.pin_code(), server_handler.pin_code());
        log::info!("  PIN codes match: {}", client_handler.pin_code());

        log::info!("8. Accept PIN on both sides");
        let (client_session, server_session) =
            tokio::try_join!(client_handler.accept(), server_handler.accept())
                .context("Failed to accept PIN on both sides")?;

        log::info!("9. Verify sessions established");
        let _ = client_session;
        let _ = server_session;
        log::info!("  [Success] Sessions successfully established via PIN accept.");

        log::info!("  AUTH-02 finished successfully");
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verify Connection Fails if One User Rejects PIN with encrypted identity.
#[test]
fn test_encrypted_v2_auth_03_pin_reject() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        log::info!("2. Start Broadcaster (Advertiser)");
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
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        log::info!("3. Client setup and credential sync");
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

        log::info!("  Simulating cloud credential sync (Advertiser -> Client)");
        establish_relationship(&mut advertiser, &mut client, VisibilityScope::Contacts).await?;

        log::info!("4. Advertiser awaits next_session() in background");
        let advertiser_handle = tokio::spawn(async move {
            let auth_result =
                service.next_session().await.context("Advertiser failed to receive session")?;
            Ok::<_, anyhow::Error>(auth_result)
        });

        log::info!("5. Client discovers and connects");
        let disc_handle = client
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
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

        log::info!("6. Get PIN Compare Handlers");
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

        log::info!("7. Client rejects PIN");
        client_handler.reject().await;

        log::info!("8. Server accepts PIN and verifies it fails/aborts");
        let server_session_res = server_handler.accept().await;
        match server_session_res {
            Ok(session) => {
                log::info!("  Server obtained session, verifying it is disconnected...");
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
                log::info!("  [Success] Server session terminated correctly.");
            }
            Err(e) => {
                log::info!("  [Success] Server accept failed as expected: {e:?}");
            }
        }

        log::info!("  AUTH-03 finished successfully");
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies that discovery and connection succeed automatically (without PIN)
/// when devices have established a "Self" relationship.
#[test]
fn test_encrypted_v2_discovery_and_connection_self_scope() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        log::info!("2. Simulating cloud credential sync (Responder -> Initiator)");
        establish_relationship(&mut responder, &mut initiator, VisibilityScope::SelfScope).await?;

        let service_id = ServiceId::from(Uuid::from_u128(888999));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responder registers service with SelfScope scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::SelfScope,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Initiator starts discovery for SelfScope scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::SelfScope))
            .await
            .context("Failed discovery")?;

        log::info!("5. Verify Initiator discovers Responder");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(15), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for encrypted discovery")??;

        log::info!("  [Success] Responder discovered successfully over encrypted SelfScope scope!");

        let s_handle = service.clone();
        let _res_handle = tokio::spawn(async move {
            let _ = handle_responder_session(s_handle.as_ref()).await;
        });

        log::info!("6. Connect to discovered device via High Bandwidth");
        let auth_res = timeout(
            Duration::from_secs(10),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout waiting for connect")?
        .context("Connect failed")?;

        let session = handle_initiator_auth_high(auth_res).await?;

        log::info!("  [Success] Session established successfully without PIN!");

        session.close().await;
        drop(disc_handle);
        drop(service);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies that discovery fails (times out) when devices have no established relationship
/// (credentials are not synced) and the responder uses "Contacts" scope.
#[test]
fn test_encrypted_v2_discovery_fails_without_credentials() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        // Register fake identity provider on responder to let it generate advertising credentials
        // but do NOT register/sync it on the initiator!
        register_provider_on_device(&mut responder, VisibilityScope::Contacts).await?;

        log::info!("2. Skip credential sync to simulate strangers");

        let service_id = ServiceId::from(Uuid::from_u128(9999));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responder registers service with Contacts scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Initiator starts discovery for Contacts scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed discovery")?;

        log::info!("5. Verify Initiator does NOT discover Responder (expect timeout)");
        let mut rx = disc_handle.discovered_devices();
        let discovery_res = timeout(Duration::from_secs(5), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await;

        assert!(discovery_res.is_err(), "Should not discover responder without credentials");
        log::info!("  [Success] Responder was not discovered (timed out as expected).");

        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

#[test]
fn test_encrypted_v2_wakeup_everyone_mode_without_credentials() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        // Note: NO credentials are registered on either initiator or responder.

        let service_id = ServiceId::from(Uuid::from_u128(999000));
        let auth_policy = AuthenticationPolicy::default();

        log::info!(
            "2. Responder registers service with Everyone scope, use_unsolicited_broadcast = false"
        );
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                false, // Do not broadcast ambiently
                None,
            ))
            .await
            .context("Failed to register service")?;

        let mut wakeup_rx = service.on_wakeup_observed();
        assert!(!*wakeup_rx.borrow(), "Should not be woken up initially");

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("3. Initiator starts discovery for Everyone scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        log::info!("4. Verify Responder observes wakeup");
        let wakeup_observed = timeout(Duration::from_secs(10), async {
            loop {
                if *wakeup_rx.borrow() {
                    return Ok::<(), anyhow::Error>(());
                }
                wakeup_rx.changed().await.context("Wakeup receiver channel closed")?;
            }
        })
        .await;

        assert!(wakeup_observed.is_ok(), "Timeout waiting for wakeup signal");
        log::info!(
            "  [Success] Responder observed wakeup signal over Everyone scope without credentials!"
        );

        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

#[test]
fn test_encrypted_v2_wakeup_self_scope_without_credentials_fails() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        // Note: NO credentials are registered on either initiator or responder.

        let service_id = ServiceId::from(Uuid::from_u128(999001));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder registers service with SelfScope scope, use_unsolicited_broadcast = false");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::SelfScope,
                auth_policy,
                false, // Do not broadcast ambiently
                None,
            ))
            .await
            .context("Failed to register service")?;

        let mut wakeup_rx = service.on_wakeup_observed();
        assert!(!*wakeup_rx.borrow(), "Should not be woken up initially");

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("3. Initiator starts discovery for SelfScope scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::SelfScope))
            .await
            .context("Failed discovery")?;

        log::info!("4. Verify Responder does NOT observe wakeup");
        let wakeup_observed = timeout(Duration::from_secs(5), async {
            loop {
                if *wakeup_rx.borrow() {
                    return Ok::<(), anyhow::Error>(());
                }
                wakeup_rx.changed().await.context("Wakeup receiver channel closed")?;
            }
        })
        .await;

        assert!(wakeup_observed.is_err(), "Should not receive wakeup signal for SelfScope without credentials");
        log::info!("  [Success] Responder did not receive wakeup signal for SelfScope, as expected.");

        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

#[test]
fn test_encrypted_v2_discovery_broadcaster_oob() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        register_provider_on_device(&mut responder, VisibilityScope::Contacts).await?;
        register_provider_on_device(&mut initiator, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(111222));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder registers service with Contacts scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("3. Initiator starts discovery");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed to start discovery")?;

        log::info!("4. Verify device is not discovered before OOB");
        let mut rx = disc_handle.discovered_devices();
        let discovery_check = timeout(Duration::from_secs(3), async {
            loop {
                {
                    let devices = rx.borrow();
                    if devices
                        .iter()
                        .any(|d| d.device_info().name().raw_device_name() == "Responder")
                    {
                        return Ok::<_, anyhow::Error>(());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await;
        assert!(discovery_check.is_err(), "Device should not be discovered before OOB exchange");

        log::info!("5. Exchange OOB (Broadcaster -> Discoverer)");
        let oob_payload = service
            .get_out_of_band_discovery_payload()
            .await
            .context("Failed to get OOB payload")?;
        log::info!("OOB payload: {oob_payload:?}");

        disc_handle
            .on_out_of_band_discovery_payload(oob_payload)
            .await
            .context("Failed to register OOB payload")?;

        log::info!("6. Verify device is discovered after OOB");
        let dev = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(d) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "Responder")
                    {
                        return Ok::<_, anyhow::Error>(d.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery after OOB")??;

        log::info!("Found responder: {:?}", dev.device_info().name());
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

#[test]
fn test_encrypted_v2_discovery_discoverer_oob() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 1 Responder)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        register_provider_on_device(&mut responder, VisibilityScope::Contacts).await?;
        register_provider_on_device(&mut initiator, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(333444));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder registers service with Contacts scope");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("3. Initiator starts discovery");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed to start discovery")?;

        log::info!("4. Verify device is not discovered before OOB");
        let mut rx = disc_handle.discovered_devices();
        let discovery_check = timeout(Duration::from_secs(3), async {
            loop {
                {
                    let devices = rx.borrow();
                    if devices
                        .iter()
                        .any(|d| d.device_info().name().raw_device_name() == "Responder")
                    {
                        return Ok::<_, anyhow::Error>(());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await;
        assert!(discovery_check.is_err(), "Device should not be discovered before OOB exchange");

        log::info!("5. Exchange OOB (Discoverer -> Broadcaster)");
        let oob_payload = disc_handle
            .get_out_of_band_discovery_payload()
            .await
            .context("Failed to get OOB payload")?;
        log::info!("OOB payload: {oob_payload:?}");

        service
            .on_out_of_band_discovery_payload(oob_payload)
            .await
            .context("Failed to register OOB payload")?;

        log::info!("6. Verify device is discovered after OOB");
        let dev = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(d) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == "Responder")
                    {
                        return Ok::<_, anyhow::Error>(d.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery after OOB")??;

        log::info!("Found responder: {:?}", dev.device_info().name());
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

#[cfg(test)]
mod codec_tests {
    use super::*;
    use crypto_provider_default::CryptoProviderImpl;
    use identity_codec::{
        api::{Codec, ConnectivityConfig, CredentialScope, DecodingResult, SectionEncoding},
        get_codec,
    };
    use identity_manager::{api::IdentityManager, get_identity_manager_for_test, types::Settings};
    use serial_test::serial;
    use std::collections::HashMap;

    struct TestEnv {
        codec: Arc<dyn Codec>,
        fake_provider: Arc<FakeIdentityProvider>,
    }

    impl TestEnv {
        async fn new(device_name: &str) -> Self {
            let identity_manager =
                Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

            identity_manager
                .set_settings(Settings {
                    device_name: device_name.to_string(),
                    device_profile_uri: None,
                    max_background_visibility: VisibilityScope::Everyone,
                    is_saved_devices_enabled: false,
                    is_background_visibility_enabled: true,
                })
                .await
                .unwrap();

            // Register FakeIdentityProvider
            let fake_provider = Arc::new(FakeIdentityProvider::new());
            let config = IdentityProviderConfig {
                provider_name: ProviderName::default(),
                visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
            };
            identity_manager.register_identity_provider(Box::new((*fake_provider).clone()), config);

            tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

            let codec = Arc::new(get_codec::<CryptoProviderImpl>(identity_manager.clone()));

            Self { codec, fake_provider }
        }
    }

    async fn run_encode_decode_test(scope: VisibilityScope) {
        let scanner = TestEnv::new("scanner_device").await;
        let broadcaster = TestEnv::new("broadcaster_device").await;

        // Sync broadcaster's local credentials for the specific scope into scanner as remote credentials
        let broadcaster_local_creds = broadcaster.fake_provider.get_local_credentials();
        let creds_to_inject = broadcaster_local_creds.get(&scope).cloned().unwrap_or_default();

        scanner.fake_provider.inject_remote_credentials(creds_to_inject).await;
        tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

        let mut sections = HashMap::new();
        let service_id = ServiceId::from_u128(12345);
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(service_id, None);

        let _ = sections
            .insert(CredentialScope::Identity(scope), SectionEncoding::Normal { service_info_map });

        let connectivity_config =
            ConnectivityConfig { l2cap_coc_psm: Some(1234), wifi_aware_supported: true };

        // Broadcaster Encodes
        let encode_result = broadcaster.codec.encode(sections, false, connectivity_config);
        assert!(encode_result.is_ok(), "Encoding failed for scope {scope:?}");
        let adv_data = encode_result.unwrap();

        // Scanner Decodes
        let decode_result = scanner.codec.decode(&adv_data.data);
        assert!(decode_result.is_ok(), "Decoding failed for scope {scope:?}");
        let decoding_result = decode_result.unwrap();

        // Verify
        assert!(
            matches!(decoding_result, DecodingResult::Decoded { .. }),
            "Expected Decoded result, got {decoding_result:?}"
        );
        if let DecodingResult::Decoded {
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn,
            service_info: decoded_service_info,
            ..
        } = decoding_result
        {
            assert_eq!(visibility_scope, scope);
            assert_eq!(decoded_device_info.device_name.raw_device_name(), "broadcaster_device");
            assert_eq!(decoded_conn.l2cap_coc_psm, Some(1234));
            assert!(decoded_conn.wifi_aware_supported);
            assert!(decoded_service_info.contains_key(&service_id));
        }
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_encode_decode_everyone() {
        run_encode_decode_test(VisibilityScope::Everyone).await;
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_encode_decode_contacts() {
        run_encode_decode_test(VisibilityScope::Contacts).await;
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_encode_decode_self_scope() {
        run_encode_decode_test(VisibilityScope::SelfScope).await;
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_self_scope_decrypts_contacts_adv() {
        let scanner = TestEnv::new("scanner_device").await;
        let broadcaster = TestEnv::new("broadcaster_device").await;

        // Sync broadcaster's SelfScope local credentials into scanner as remote credentials
        let broadcaster_local_creds = broadcaster.fake_provider.get_local_credentials();
        let self_creds =
            broadcaster_local_creds.get(&VisibilityScope::SelfScope).cloned().unwrap_or_default();

        scanner.fake_provider.inject_remote_credentials(self_creds).await;
        tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

        let mut sections = HashMap::new();
        let service_id = ServiceId::from_u128(555666);
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(service_id, None);

        // Broadcaster encodes a Contacts advertisement
        let _ = sections.insert(
            CredentialScope::Identity(VisibilityScope::Contacts),
            SectionEncoding::Normal { service_info_map },
        );

        let connectivity_config =
            ConnectivityConfig { l2cap_coc_psm: Some(999), wifi_aware_supported: true };

        let encode_result = broadcaster.codec.encode(sections, false, connectivity_config);
        assert!(encode_result.is_ok(), "Encoding failed");
        let adv_data = encode_result.unwrap();

        // Scanner Decodes
        let decode_result = scanner.codec.decode(&adv_data.data);
        assert!(decode_result.is_ok(), "Decoding failed");
        let decoding_result = decode_result.unwrap();

        // Verify it is decoded as SelfScope!
        assert!(
            matches!(decoding_result, DecodingResult::Decoded { .. }),
            "Expected Decoded result, got {decoding_result:?}"
        );
        if let DecodingResult::Decoded {
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn,
            service_info: decoded_service_info,
            ..
        } = decoding_result
        {
            assert_eq!(visibility_scope, VisibilityScope::SelfScope);
            assert_eq!(decoded_device_info.device_name.raw_device_name(), "broadcaster_device");
            assert_eq!(decoded_conn.l2cap_coc_psm, Some(999));
            assert!(decoded_conn.wifi_aware_supported);
            assert!(decoded_service_info.contains_key(&service_id));
        }
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_wakeup_everyone_mode_without_credentials() {
        // Create broadcaster without any registered identity providers (no credentials)
        let broadcaster_im =
            Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        broadcaster_im
            .set_settings(Settings {
                device_name: "broadcaster_no_creds".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: true,
            })
            .await
            .unwrap();
        let broadcaster_codec = Arc::new(get_codec::<CryptoProviderImpl>(broadcaster_im));

        let service_id = ServiceId::from_u128(111222);

        // Everyone mode wakeup should succeed even without credentials
        let encode_result = broadcaster_codec.encode_wakeup(VisibilityScope::Everyone, service_id);
        assert!(
            encode_result.is_ok(),
            "Everyone mode wakeup failed without credentials: {encode_result:?}"
        );
        let adv_list = encode_result.unwrap();
        assert_eq!(adv_list.len(), 1);
        let adv_data = adv_list.first().unwrap();

        // Create scanner also without any credentials
        let scanner_im = Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        scanner_im
            .set_settings(Settings {
                device_name: "scanner_no_creds".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: true,
            })
            .await
            .unwrap();
        let scanner_codec = Arc::new(get_codec::<CryptoProviderImpl>(scanner_im));

        let decode_result = scanner_codec.decode(&adv_data.data);
        assert!(decode_result.is_ok(), "Wakeup decoding failed");
        let decoding_result = decode_result.unwrap();

        assert!(
            matches!(decoding_result, DecodingResult::Wakeup { .. }),
            "Expected Wakeup result, got {decoding_result:?}"
        );
        if let DecodingResult::Wakeup { service_id: decoded_service_id, visibility_scope } =
            decoding_result
        {
            assert_eq!(visibility_scope, VisibilityScope::Everyone);
            assert_eq!(decoded_service_id.as_u128(), service_id.as_u128());
        }
    }

    #[tokio::test]
    #[serial]
    async fn test_encrypted_v2_wakeup_self_scope_without_credentials_fails() {
        let broadcaster_im =
            Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        broadcaster_im
            .set_settings(Settings {
                device_name: "broadcaster_no_creds".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: true,
            })
            .await
            .unwrap();
        let broadcaster_codec = Arc::new(get_codec::<CryptoProviderImpl>(broadcaster_im));

        let service_id = ServiceId::from_u128(333444);

        // SelfScope mode wakeup requires credentials, so it must fail
        let encode_result = broadcaster_codec.encode_wakeup(VisibilityScope::SelfScope, service_id);
        assert!(
            encode_result.is_err(),
            "SelfScope mode wakeup unexpectedly succeeded without credentials"
        );
    }
}
