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
use crate::session::encrypted::establish_relationship;
use anyhow::Context as _;
use nearby_core::api::{
    AuthenticationPolicy, DiscoveryConfig, OptimizationProfile, ServiceConfig, ServiceId,
    VisibilityScope,
};
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Verifies Noise KK Zero-RTT fast-path handshake for pre-verified contacts over NFC.
#[test]
fn test_nfc_noise_kk_zero_rtt() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Encrypted Virtual Environment (NFC Known Contact)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&initiator);
        env.register_device(&responder);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        log::info!("2. Establish Contact Credentials Relationship (Responders <-> Initiator)");
        establish_relationship(&mut responder, &mut initiator, VisibilityScope::Contacts).await?;

        let service_id = ServiceId::from(Uuid::from_u128(300));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("3. Responder Registers Service with Contacts scope");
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

        tokio::time::sleep(Duration::from_millis(300)).await;

        log::info!("4. Initiator Starts Discovery with Contacts scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Contacts))
            .await
            .context("Failed discovery")?;

        log::info!("5. Trigger NFC Physical Tap");
        env.trigger_nfc_tap(&initiator, &responder);

        log::info!("6. Wait for Responder to be Discovered");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(10), async {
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
        .context("Timeout waiting for NFC discovery")??;

        log::info!("7. Spawn Responder Session Task");
        let service_clone = service.clone();
        let responder_task =
            tokio::spawn(async move { handle_responder_session(service_clone.as_ref()).await });

        log::info!("8. Initiator Connects (Noise KK Fast Path)");
        let auth_res = timeout(
            Duration::from_secs(10),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                default_session_config(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout creating NFC session")?
        .context("NFC session creation failed")?;

        let initiator_session = handle_initiator_auth_high(auth_res).await?;
        let responder_session = responder_task.await??;

        log::info!("  [Success] NFC Noise KK Session established successfully!");

        initiator_session.close().await;
        responder_session.close().await;
        drop(disc_handle);
        drop(service);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies Noise NN ephemeral 3-step handshake for unknown strangers over NFC.
#[test]
fn test_nfc_noise_nn_stranger() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Unencrypted Virtual Environment (NFC Stranger)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&initiator);
        env.register_device(&responder);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let service_id = ServiceId::from(Uuid::from_u128(301));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder Registers Service with Everyone scope");
        let service = responder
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

        let _vis = service.request_temporary_public_visibility().await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        log::info!("3. Initiator Starts Discovery with Everyone scope");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        log::info!("4. Trigger NFC Physical Tap");
        env.trigger_nfc_tap(&initiator, &responder);

        log::info!("5. Wait for Responder to be Discovered");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(10), async {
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
        .context("Timeout waiting for NFC discovery")??;

        log::info!("6. Spawn Responder Session Task");
        let service_clone = service.clone();
        let responder_task =
            tokio::spawn(async move { handle_responder_session(service_clone.as_ref()).await });

        log::info!("7. Initiator Connects (Noise NN Ephemeral 3-Step Path)");
        let auth_res = timeout(
            Duration::from_secs(10),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                default_session_config(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout creating NFC session")?
        .context("NFC session creation failed")?;

        let initiator_session = handle_initiator_auth_high(auth_res).await?;
        let responder_session = responder_task.await??;

        log::info!("  [Success] NFC Noise NN Ephemeral Session established successfully!");

        initiator_session.close().await;
        responder_session.close().await;
        drop(disc_handle);
        drop(service);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies automatic PIN comparison acceptance / bypass on NFC physical tap connections.
#[test]
fn test_nfc_pin_bypass_on_tap() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup PIN Verification Scenario (NFC Tap)");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;

        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        let mut responder = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&initiator);
        env.register_device(&responder);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        let service_id = ServiceId::from(Uuid::from_u128(302));
        // Require PIN comparison / fallback
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder Registers Service requiring PIN comparison");
        let service = responder
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await?;

        let _vis = service.request_temporary_public_visibility().await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        log::info!("3. Initiator Starts Discovery and Taps NFC");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        env.trigger_nfc_tap(&initiator, &responder);

        log::info!("4. Discover Responder Device");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(10), async {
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
        .context("Timeout waiting for NFC discovery")??;

        log::info!("5. Establish Session & Verify PIN Handling");
        let service_clone = service.clone();
        let responder_task =
            tokio::spawn(async move { handle_responder_session(service_clone.as_ref()).await });

        let auth_res = timeout(
            Duration::from_secs(10),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                default_session_config(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout creating NFC session")?
        .context("NFC session creation failed")?;

        let initiator_session = handle_initiator_auth_high(auth_res).await?;
        let responder_session = responder_task.await??;

        log::info!("  [Success] NFC Session established with automatic PIN acceptance.");

        initiator_session.close().await;
        responder_session.close().await;
        drop(disc_handle);
        drop(service);

        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}
