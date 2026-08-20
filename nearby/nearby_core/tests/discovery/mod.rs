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

mod nfc;

/// Verifies basic discovery lifecycle.
/// Test ID: ADV-01 / DISC-01 / DISC-02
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
        println!("1. Setup Virtual Environment");
        let env = Environment::new();
        let _temp_dir = setup_unified_protocol()?;
        let service_id = ServiceId::from(Uuid::from_u128(100));

        println!("2. Start Broadcaster (Responder)");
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

        tokio::time::sleep(Duration::from_millis(200)).await;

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
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        println!("3. Start Discovery (Initiator)");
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

        tokio::time::sleep(Duration::from_millis(200)).await;

        let disc_handle = initiator
            .get_d2d_client()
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
                        .find(|d| d.device_info().name().raw_device_name().contains("Responder"))
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        assert!(discovered_device.device_info().name().raw_device_name().contains("Responder"));
        println!("  [Success] Responder discovered correctly.");

        println!("5. Verify Discovery Filter (DISC-02)");
        let other_service_id = ServiceId::from(Uuid::from_u128(99999));
        let disc_handle_filtered = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(other_service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery 2")?;
        let rx_filtered = disc_handle_filtered.discovered_devices();
        {
            let devices = rx_filtered.borrow();
            assert!(
                !devices.iter().any(|d| d
                    .device_info()
                    .name()
                    .raw_device_name()
                    .contains("Responder")),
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

/// Verifies that mDNS discovery respects Wi-Fi AP isolation.
/// Devices on different SSIDs should not discover each other.
/// Devices on the same SSID should discover each other.
#[test]
fn test_v2_discovery_wifi_ap_isolation() -> anyhow::Result<()> {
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

        println!("2. Start Advertiser (Responder) on WiFi-A");
        let mut responder = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&responder);
        env.connect_to_wifi(&responder, "WiFi-A");

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        // Disable BLE so we only test mDNS
        responder.ble().set_radio_enabled(false);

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
            .context("Failed to register service")?;

        let _vis =
            service.request_temporary_public_visibility().await.context("Failed visibility")?;

        println!("3. Start Discoverer (Initiator) on WiFi-B (Isolated)");
        let mut initiator = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&initiator);
        env.connect_to_wifi(&initiator, "WiFi-B");

        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        // Disable BLE
        initiator.ble().set_radio_enabled(false);

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await
            .context("Failed discovery")?;

        println!("4. Verify NO Discovery (Isolated)");
        let mut rx = disc_handle.discovered_devices();
        let discovery_res = timeout(Duration::from_secs(3), async {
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

        assert!(discovery_res.is_err(), "Should not discover responder on different SSID");
        println!("  [Success] No discovery across different SSIDs.");

        println!("5. Move Discoverer to WiFi-A (Same SSID)");
        env.disconnect_from_wifi(&initiator);
        env.connect_to_wifi(&initiator, "WiFi-A");

        println!("6. Verify Discovery (Same SSID)");
        let discovered_device = timeout(Duration::from_secs(5), async {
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
        .context("Timeout waiting for discovery after moving to same SSID")??;

        assert!(discovered_device.device_info().name().raw_device_name().contains("Responder"));
        println!("  [Success] Responder discovered correctly on same SSID.");

        println!("7. Clean up");
        drop(service);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

#[test]
fn test_mdns_stale_entry_after_stop_discovery() -> anyhow::Result<()> {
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

        println!("2. Start Advertiser (Responder)");
        let mut responder = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&responder);
        responder.ble().set_radio_enabled(false);

        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Responder".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        let auth_policy =
            AuthenticationPolicy::default();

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

        println!("3. Start Discovery (Initiator)");
        let mut initiator = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&initiator);
        initiator.ble().set_radio_enabled(false);
        initiator
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: "Initiator".to_string(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        println!("4. Verify Discovery (Initial)");
        let mut rx = disc_handle.discovered_devices();
        timeout(Duration::from_secs(5), async {
            loop {
                {
                    let devices = rx.borrow();
                    if devices.iter().any(|d| d.device_info().name().raw_device_name().contains("Responder")) {
                        break;
                    }
                }
                rx.changed().await?;
            }
            Ok::<(), anyhow::Error>(())
        })
        .await
        .context("Timeout waiting for initial discovery")??;

        println!("5. Stop Discovery on Initiator");
        disc_handle.close().await;

        println!("6. Stop Service on Responder (Offline)");
        service.unregister().await;

        // Wait a bit to ensure offline status propagates if there were any active background scans
        tokio::time::sleep(Duration::from_millis(500)).await;

        println!("7. Restart Discovery on Initiator");
        let disc_handle_2 = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        println!("8. Verify Responder is NOT discovered (Tracker should be clean)");
        let mut rx_2 = disc_handle_2.discovered_devices();

        // We expect NO devices to be discovered.
        // If the bug is present, the stale mDNS entry will be immediately returned from the tracker.
        let discovery_result = timeout(Duration::from_secs(3), async {
            loop {
                {
                    let devices = rx_2.borrow();
                    if devices.iter().any(|d| d.device_info().name().raw_device_name().contains("Responder")) {
                        return Ok::<_, anyhow::Error>(true);
                    }
                }
                rx_2.changed().await?;
            }
        })
        .await;

        assert!(
            discovery_result.is_err(),
            "Should NOT have discovered the responder after it went offline and discovery was restarted"
        );
        println!("  [Success] Stale entry was successfully cleared.");

        disc_handle_2.close().await;
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

#[test]
fn test_integration_name_preservation_mdns_to_ble_legacy() -> anyhow::Result<()> {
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
        let service_id = ServiceId::from(Uuid::from_u128(10));

        println!("2. Start Broadcaster (Responder) with Legacy BLE only");
        // Responder configured with support_extended_adv = false
        let mut responder = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            support_extended_adv: false,
        });
        env.register_device(&responder);

        // Long name will be truncated in unextended BLE legacy advertisements
        let long_name = "Sarah's Very Long Phone Name That Truncates".to_string();
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: long_name.clone(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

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

        println!("3. Start Discoverer (Initiator) with Extended BLE");
        let mut initiator = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&initiator);

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        println!("4. Verify Discovery (Initial - Full Name via mDNS)");
        let mut rx = disc_handle.discovered_devices();

        let discovered_device = timeout(Duration::from_secs(5), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == long_name)
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for full name discovery via mDNS")??;

        assert_eq!(discovered_device.device_info().name().raw_device_name(), long_name);
        assert!(!discovered_device.device_info().name().is_truncated());
        println!("  [Success] Discovered full name: {long_name}");

        println!("5. Disconnect Responder from Wifi (Lose mDNS)");
        env.disconnect_from_wifi(&responder);

        // Wait for the mDNS offline event to propagate and the tracker to rebuild.
        // The initiator is now left only with the BLE legacy advertisement (which has the truncated name).
        // The full name should be preserved.
        tokio::time::sleep(Duration::from_millis(1000)).await;

        println!("6. Verify Name Preservation (Should still see full name)");
        {
            let devices = rx.borrow();
            let dev = devices
                .iter()
                .find(|d| d.device_info().id() == discovered_device.device_info().id())
                .context("Device lost completely")?;

            assert_eq!(dev.device_info().name().raw_device_name(), long_name);
            assert!(!dev.device_info().name().is_truncated());
        }
        println!("  [Success] Full name was preserved after losing mDNS.");

        drop(service);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

#[test]
fn test_integration_ble_legacy_only_discovery() -> anyhow::Result<()> {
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
        let service_id = ServiceId::from(Uuid::from_u128(11));

        println!("2. Start Broadcaster (Responder) with Legacy BLE only");
        let mut responder = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            support_extended_adv: false,
        });
        env.register_device(&responder);
        env.connect_to_wifi(&responder, "ResponderWiFi");

        let long_name = "Sarah's Very Long Phone Name That Truncates".to_string();
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: long_name.clone(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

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

        println!("3. Start Discoverer (Initiator) with Extended BLE");
        let mut initiator = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            ..Default::default()
        });
        env.register_device(&initiator);
        env.connect_to_wifi(&initiator, "InitiatorWiFi");

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        println!("4. Verify Discovery (Truncated Name)");
        let mut rx = disc_handle.discovered_devices();

        let discovered_device = timeout(Duration::from_secs(5), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() != "Temporary Device")
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for discovery")??;

        let discovered_name = discovered_device.device_info().name();
        assert!(discovered_name.is_truncated());
        assert!(long_name.starts_with(discovered_name.raw_device_name()));
        assert_ne!(discovered_name.raw_device_name(), "Temporary Device");
        assert!(discovered_name.raw_device_name().len() < long_name.len());
        println!("  [Success] Discovered truncated name: {}", discovered_name.raw_device_name());

        drop(service);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

#[test]
fn test_integration_ble_legacy_and_extended_merge() -> anyhow::Result<()> {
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
        let service_id = ServiceId::from(Uuid::from_u128(12));

        println!(
            "2. Start Broadcaster (Responder) with Extended BLE (Concurrent legacy + extended)"
        );
        let mut responder = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            support_extended_adv: true,
        });
        env.register_device(&responder);
        env.connect_to_wifi(&responder, "ResponderWiFi");

        let long_name = "Sarah's Very Long Phone Name That Truncates".to_string();
        responder
            .get_identity_manager_client()
            .set_settings(identity_manager::types::Settings {
                device_name: long_name.clone(),
                is_background_visibility_enabled: true,
                ..Default::default()
            })
            .await?;

        tokio::time::sleep(Duration::from_millis(200)).await;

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

        println!("3. Start Discoverer (Initiator) with Extended BLE");
        let mut initiator = DeviceSimulator::new(SimulatorConfig {
            supports_wfd: false,
            supports_aware: false,
            support_extended_adv: true,
        });
        env.register_device(&initiator);
        env.connect_to_wifi(&initiator, "InitiatorWiFi");

        let disc_handle = initiator
            .get_d2d_client()
            .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
            .await?;

        println!("4. Verify Discovery (Full Name via Merge)");
        let mut rx = disc_handle.discovered_devices();

        let discovered_device = timeout(Duration::from_secs(5), async {
            loop {
                {
                    let devices = rx.borrow();
                    if let Some(dev) = devices
                        .iter()
                        .find(|d| d.device_info().name().raw_device_name() == long_name)
                    {
                        return Ok::<_, anyhow::Error>(dev.clone());
                    }
                }
                rx.changed().await.context("Discovery channel closed")?;
            }
        })
        .await
        .context("Timeout waiting for full name discovery via merge")??;

        assert_eq!(discovered_device.device_info().name().raw_device_name(), long_name);
        assert!(!discovered_device.device_info().name().is_truncated());
        println!("  [Success] Discovered full name: {long_name}");

        drop(service);
        Ok::<(), anyhow::Error>(())
    })?;

    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}
