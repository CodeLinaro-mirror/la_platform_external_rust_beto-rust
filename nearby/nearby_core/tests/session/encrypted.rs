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
    default_session_config, handle_initiator_auth_high, handle_responder_session,
    setup_unified_protocol,
};
use anyhow::Context as _;
use nearby_core::api::{
    AuthenticationPolicy, ClientSession, DiscoveryConfig, OptimizationProfile,
    ServerSideClientSession, ServiceConfig, ServiceId, SessionConfig, VisibilityScope,
};
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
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

    let client_local_creds = client_provider.get_local_credentials();
    let client_creds_for_scope =
        client_local_creds.get(&scope).context("No credentials found for scope")?;
    advertiser_provider.inject_remote_credentials(client_creds_for_scope.clone()).await;

    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;
    Ok(())
}

/// Establishes a relationship where multiple senders sync credentials to a single receiver.
pub async fn establish_multiple_relationships(
    senders: &mut [&mut DeviceSimulator],
    receiver: &mut DeviceSimulator,
    scope: VisibilityScope,
) -> anyhow::Result<()> {
    // Wait for asynchronous preference updates to apply unscoped metadata to the credential builders.
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let receiver_provider = register_provider_on_device(receiver, scope).await?;
    let mut all_creds = Vec::new();
    for sender in senders {
        let sender_provider = register_provider_on_device(sender, scope).await?;
        let local_creds = sender_provider.get_local_credentials();
        let creds_for_scope = local_creds.get(&scope).context("No credentials found for scope")?;
        all_creds.extend(creds_for_scope.clone());
    }
    receiver_provider.inject_remote_credentials(all_creds).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;
    Ok(())
}

/// Verifies 1:M Integration simulation scenarios with encrypted identities.
#[test]
fn test_encrypted_v2_one_to_many() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Environment (1 Initiator, 2 Responders)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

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

        log::info!("2. Simulating cloud credential sync (Responders -> Initiator)");
        establish_multiple_relationships(
            &mut [&mut responder_a, &mut responder_b],
            &mut initiator,
            VisibilityScope::Contacts,
        )
        .await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responders register service with Contacts scope");
        let service_a = responder_a
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy.clone(),
                true,
                None,
            ))
            .await
            .context("Failed to register service A")?;

        let service_b = responder_b
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Contacts,
                auth_policy,
                true,
                None,
            ))
            .await
            .context("Failed to register service B")?;

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Initiator starts discovery for Contacts scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed discovery")?;

        log::info!("5. Wait for both responders to be discovered");
        let mut rx = disc_handle.discovered_devices();
        let (dev1, dev2) = timeout(Duration::from_secs(20), async {
            loop {
                {
                    let devices = rx.borrow();
                    log::info!("  Current discovered devices count: {}", devices.len());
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
            let _ = handle_responder_session(h_a.as_ref()).await;
        });
        let h_b = service_b.clone();
        let _res_b_handle = tokio::spawn(async move {
            let _ = handle_responder_session(h_b.as_ref()).await;
        });

        log::info!("6. Connect to first discovered device via HIGH BANDWIDTH");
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

        let session1 = timeout(Duration::from_secs(3), handle_initiator_auth_high(auth_res1))
            .await
            .context("Timeout handling auth 1")??;
        log::info!("  [Initiator] Session 1 established via High Bandwidth");

        log::info!("7. Connect to second discovered device via HIGH BANDWIDTH");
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

        let session2 = timeout(Duration::from_secs(3), handle_initiator_auth_high(auth_res2))
            .await
            .context("Timeout handling auth 2")??;
        log::info!("  [Initiator] Session 2 established via High Bandwidth");

        log::info!("8. Cleanup");
        session1.close().await;
        session2.close().await;

        drop(disc_handle);
        drop(service_a);
        drop(service_b);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies an Advertiser Can Handle Multiple Concurrent Clients with encrypted identities.
#[test]
fn test_encrypted_v2_conn_01_multiple_clients() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Scenario (1 Advertiser, 2 Clients)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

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

        log::info!("2. Simulating cloud credential sync (Advertiser -> Clients)");
        establish_relationship(&mut advertiser, &mut client_b, VisibilityScope::Contacts).await?;
        establish_relationship(&mut advertiser, &mut client_c, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(100));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Advertiser registers service with Contacts scope");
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

        tokio::time::sleep(Duration::from_millis(500)).await;

        log::info!("4. Clients start Discovery and connect");
        let service_id_clone = service_id;
        async fn run_client(
            client: &mut DeviceSimulator,
            sid: ServiceId,
            name: &'static str,
        ) -> anyhow::Result<Box<dyn ClientSession>> {
            log::info!("  [{name}] Starting discovery...");
            let disc_handle = client
                .get_d2d_client()
                .start_discovery(DiscoveryConfig::new(sid, VisibilityScope::Contacts))
                .await
                .context("Failed discovery")?;

            log::info!("  [{name}] Waiting for discovery...");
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

            log::info!("  [{name}] Connecting...");
            let auth_res = dev
                .create_session(
                    OptimizationProfile::BulkTransfer,
                    default_session_config(),
                    CancellationToken::new(),
                )
                .await
                .context("Failed to create session")?;

            log::info!("  [{name}] Handling auth...");
            let session = handle_initiator_auth_high(auth_res).await?;
            log::info!("  [{name}] Connected!");
            Ok(session)
        }

        log::info!("5. Advertiser awaits next_session() in a loop");
        let s_handle = service.clone();
        let advertiser_handle = tokio::spawn(async move {
            let auth_res1 = s_handle.next_session().await.context("Failed to get session 1")?;
            let sess1 = match auth_res1 {
                nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => {
                    session
                }
                nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?,
            };
            let auth_res2 = s_handle.next_session().await.context("Failed to get session 2")?;
            let sess2 = match auth_res2 {
                nearby_core::api::ServerAuthenticationResult::Authenticated { session, .. } => {
                    session
                }
                nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler,
                    ..
                } => pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?,
            };
            Ok::<_, anyhow::Error>((sess1, sess2))
        });

        let session_b = run_client(&mut client_b, service_id_clone, "ClientB").await?;
        let session_c = run_client(&mut client_c, service_id_clone, "ClientC").await?;

        let (_sess1, _sess2) = timeout(Duration::from_secs(30), advertiser_handle)
            .await
            .context("Timeout waiting for advertiser sessions")??
            .context("Error in advertiser session loop")?;

        log::info!("  [Success] Advertiser received two sessions.");

        session_b.close().await;
        session_c.close().await;

        log::info!("  CONN-01 finished successfully");
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verify Server Session Ends When Client Closes Connection with encrypted identities.
#[test]
fn test_encrypted_v2_conn_02_client_close() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            let _ = env_logger::Builder::from_env(
                env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
            )
            .is_test(true)
            .try_init();

            log::info!("1. Setup Scenario (1 Advertiser, 1 Client)");
            let env = Environment::new();
            let _temp_dir = setup_unified_protocol()?;

            let mut advertiser = DeviceSimulator::new(SimulatorConfig::default());
            let mut client = DeviceSimulator::new(SimulatorConfig::default());

            env.register_device(&advertiser);
            env.register_device(&client);

            advertiser
                .get_identity_manager_client()
                .set_settings(identity_manager::types::Settings {
                    device_name: "Advertiser".to_string(),
                    is_background_visibility_enabled: true,
                    ..Default::default()
                })
                .await?;

            client
                .get_identity_manager_client()
                .set_settings(identity_manager::types::Settings {
                    device_name: "Client".to_string(),
                    is_background_visibility_enabled: true,
                    ..Default::default()
                })
                .await?;

            log::info!("2. Simulating cloud credential sync (Advertiser -> Client)");
            establish_relationship(&mut advertiser, &mut client, VisibilityScope::Contacts).await?;

            let service_id = ServiceId::from(Uuid::from_u128(100));
            let auth_policy = AuthenticationPolicy::default();

            log::info!("3. Advertiser registers service with Contacts scope");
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

            tokio::time::sleep(Duration::from_millis(500)).await;

            log::info!("4. Client discovers and connects");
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
                        if let Some(d) = devices.first() {
                            return Ok::<_, anyhow::Error>(d.clone());
                        }
                    }
                    rx.changed().await.context("Discovery channel closed")?;
                }
            })
            .await
            .context("Timeout waiting for discovery")??;

            log::info!("5. Advertiser accepts session in background");
            let s_handle = service.clone();
            let advertiser_handle: tokio::task::JoinHandle<
                Result<Box<dyn ServerSideClientSession>, anyhow::Error>,
            > = tokio::spawn(async move {
                log::info!("[Advertiser] Calling next_session()...");
                let auth_result = s_handle.next_session().await.context("No session received")?;
                log::info!("[Advertiser] next_session() returned!");
                match auth_result {
                    nearby_core::api::ServerAuthenticationResult::Authenticated {
                        session, ..
                    } => Ok(session),
                    nearby_core::api::ServerAuthenticationResult::PinCodeCompareRequired {
                        pin_compare_handler,
                        ..
                    } => Ok(pin_compare_handler
                        .accept()
                        .await
                        .map_err(|e| anyhow::anyhow!("{e:?}"))?),
                }
            });

            let auth_res = dev
                .create_session(
                    OptimizationProfile::BulkTransfer,
                    default_session_config(),
                    CancellationToken::new(),
                )
                .await
                .context("Failed to create session")?;

            let client_session = handle_initiator_auth_high(auth_res).await?;
            let server_session = advertiser_handle.await??;

            let (exit_tx, exit_rx) = oneshot::channel();
            let session_clone = server_session.box_clone();
            tokio::spawn(async move {
                while let Some(_event) = session_clone.client_session_event().await {
                    // Ignore events
                }
                let _ = exit_tx.send(());
            });

            log::info!("6. Client closes session");
            client_session.close().await;

            log::info!("7. Verify Advertiser's event loop exits");
            timeout(Duration::from_secs(5), exit_rx)
                .await
                .context("Timeout waiting for server session event loop to exit")?
                .context("Exit channel closed without message")?;

            log::info!("  [Success] Server session event loop exited correctly.");
            log::info!("  CONN-02 finished successfully");
            Ok::<(), anyhow::Error>(())
        })
        .await
        .context("Overall test timeout")?
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}
