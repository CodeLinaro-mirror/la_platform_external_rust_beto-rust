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
    AuthenticationPolicy, DiscoveryConfig, ServiceConfig, ServiceId, VisibilityScope,
};
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

/// Verifies basic NFC discovery flow when triggered via physical tap gesture.
#[test]
fn test_nfc_tap_discovery() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(200));

        log::info!("2. Start Broadcaster (Responder)");
        let mut responder = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&responder);

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "NfcResponder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(100)).await;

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
            .await
            .context("Failed to register service on Responder")?;

        let _vis = service
            .request_temporary_public_visibility()
            .await
            .context("Failed public visibility")?;

        log::info!("3. Start Discovery (Initiator)");
        let mut initiator = DeviceSimulator::new(SimulatorConfig::default());
        env.register_device(&initiator);

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "NfcInitiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(100)).await;

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed to start discovery on Initiator")?;

        log::info!("4. Trigger Physical NFC Tap");
        env.trigger_nfc_tap(&initiator, &responder);

        log::info!("5. Verify Discovery on Initiator");
        let mut rx = disc_handle.discovered_devices();
        let discovered_device = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name().contains("NfcResponder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for NFC discovery")??;

        assert!(discovered_device.device_info().name().raw_device_name().contains("NfcResponder"));
        log::info!("  [Success] NfcResponder discovered correctly via NFC tap.");

        drop(disc_handle);
        drop(service);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// Verifies Dual-Role NFC Time-Slicing Scheduler when both devices advertise & discover concurrently.
#[test]
fn test_nfc_dual_role_time_slicing() -> anyhow::Result<()> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;

    runtime.block_on(async {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,quiche=warn,http3=warn,h3=warn"),
        )
        .is_test(true)
        .try_init();

        log::info!("1. Setup Virtual Environment for Dual-Role Test");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(201));

        let mut dev_a = DeviceSimulator::new(SimulatorConfig::default());
        let mut dev_b = DeviceSimulator::new(SimulatorConfig::default());

        env.register_device(&dev_a);
        env.register_device(&dev_b);

        dev_a
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "DeviceA".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        dev_b
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "DeviceB".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(100)).await;

        let auth_policy = AuthenticationPolicy::default();

        log::info!("2. Both Devices Register Service AND Start Discovery (Dual-Role)");
        let service_a = dev_a
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy.clone(),
                true,
                None,
            ))
            .await?;
        let _vis_a = service_a.request_temporary_public_visibility().await?;

        let service_b = dev_b
            .get_d2d_client()
            .register_service(ServiceConfig::new(
                service_id,
                VisibilityScope::Everyone,
                auth_policy,
                true,
                None,
            ))
            .await?;
        let _vis_b = service_b.request_temporary_public_visibility().await?;

        let disc_a = dev_a
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;
        let disc_b = dev_b
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        log::info!("3. Trigger Physical Tap between Dual-Role Devices");
        env.trigger_nfc_tap(&dev_a, &dev_b);

        log::info!("4. Verify At Least One Device Discovers The Other");
        let mut rx_a = disc_a.discovered_devices();
        let mut rx_b = disc_b.discovered_devices();

        let res = timeout(Duration::from_secs(10), async {
            loop {
                {
                    let devices_a = rx_a.borrow();
                    if devices_a
                        .iter()
                        .any(|d| d.device_info().name().raw_device_name().contains("DeviceB"))
                    {
                        log::info!("  Device A discovered Device B!");
                        return Ok::<_, anyhow::Error>("A_found_B");
                    }
                    let devices_b = rx_b.borrow();
                    if devices_b
                        .iter()
                        .any(|d| d.device_info().name().raw_device_name().contains("DeviceA"))
                    {
                        log::info!("  Device B discovered Device A!");
                        return Ok::<_, anyhow::Error>("B_found_A");
                    }
                }
                tokio::select! {
                    res_a = rx_a.changed() => { let _ = res_a; },
                    res_b = rx_b.changed() => { let _ = res_b; },
                }
            }
        })
        .await
        .context("Timeout waiting for dual-role discovery")??;

        log::info!("  [Success] Dual-Role NFC discovery completed without deadlock: {res}");

        drop(disc_a);
        drop(disc_b);
        drop(service_a);
        drop(service_b);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}
