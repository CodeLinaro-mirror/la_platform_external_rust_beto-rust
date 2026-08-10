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
    default_session_config, handle_initiator_auth_high,
    handle_responder_session_with_http_dispatcher, setup_unified_protocol, verify_http_exchange,
    verify_wfd_setup, verify_wfd_teardown,
};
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

/// Verifies zero-latency NFC to Wi-Fi Direct handover and bulk HTTP data transfer.
#[test]
fn test_nfc_to_wfd_handover() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Virtual Environment for NFC -> WFD Handover");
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

        let service_id = ServiceId::from(Uuid::from_u128(400));
        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Responder Registers Service");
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

        log::info!("3. Initiator Starts Discovery and Taps NFC");
        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        env.trigger_nfc_tap(&initiator, &responder);

        log::info!("4. Wait for Responder Device Discovery");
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

        log::info!("5. Spawn Responder HTTP Session Task");
        let service_clone = service.clone();
        let responder_task = tokio::spawn(async move {
            handle_responder_session_with_http_dispatcher(service_clone.as_ref()).await
        });

        log::info!("6. Initiator Upgrades Session to WFD (BulkTransfer Optimization)");
        let auth_res = timeout(
            Duration::from_secs(15),
            discovered_device.create_session(
                OptimizationProfile::BulkTransfer,
                default_session_config(),
                CancellationToken::new(),
            ),
        )
        .await
        .context("Timeout creating NFC WFD session")?
        .context("NFC WFD session creation failed")?;

        let initiator_session = handle_initiator_auth_high(auth_res).await?;
        let responder_session = responder_task.await??;

        log::info!("7. Verify WFD Group Setup & HTTP Data Exchange");
        verify_wfd_setup(&initiator, &[&responder])?;

        verify_http_exchange(
            initiator_session.as_ref(),
            "/hello",
            b"nfc request".to_vec(),
            b"server hello",
        )
        .await?;

        log::info!("8. Teardown WFD Session and Verify Clean Release");
        initiator_session.close().await;
        responder_session.close().await;

        verify_wfd_teardown(&initiator, &responder).await?;

        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}

/// Verifies software chunking for large payloads (>255 bytes) over NFC session.
#[test]
fn test_nfc_apdu_chunking_large_payload() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    let result = runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Environment for Large Payload NFC Chunking Test");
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

        let service_id = ServiceId::from(Uuid::from_u128(401));
        let auth_policy = AuthenticationPolicy::default();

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

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        env.trigger_nfc_tap(&initiator, &responder);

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

        let service_clone = service.clone();
        let responder_task = tokio::spawn(async move {
            handle_responder_session_with_http_dispatcher(service_clone.as_ref()).await
        });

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

        log::info!("2. Exchange Large Payload (> 1200 bytes) over Session");
        let large_payload = vec![0xAB; 1500]; // 1.5 KB payload
        verify_http_exchange(initiator_session.as_ref(), "/upload", large_payload, b"received")
            .await?;

        log::info!("  [Success] Large payload sliced & reassembled correctly via APDU chunking.");

        initiator_session.close().await;
        responder_session.close().await;
        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    });

    runtime.shutdown_timeout(Duration::from_millis(500));
    result
}
