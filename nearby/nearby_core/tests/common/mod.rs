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

use anyhow::Context as _;
use std::time::Duration;
use tokio::time::timeout;

use nearby_core::api::{
    AuthenticationPolicy, AuthenticationResult, ClientSession, DiscoveredDevice, DiscoveryConfig,
    HttpRequest, HttpResponse, RegisteredService, ServerSideClientSession,
    ServerSideClientSessionEvent, ServiceConfig, ServiceId, SessionConfig, StatusCode,
    VisibilityScope,
};
use nearby_core::ServerAuthenticationResult;
use nearby_core_test_utils::device::{DeviceSimulator, SimulatorConfig};
use nearby_core_test_utils::environment::Environment;

/// Sets up the test environment for the unified protocol harness (temp directories).
pub fn setup_unified_protocol() -> anyhow::Result<tempfile::TempDir> {
    let temp_dir = tempfile::tempdir()?;
    Ok(temp_dir)
}

/// Sets up a pair of 1 Initiator and 1 Advertiser device simulator.
pub async fn setup_device_pair(
    env: &Environment,
) -> anyhow::Result<(DeviceSimulator, DeviceSimulator)> {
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
        .await
        .context("Failed to set Advertiser settings")?;

    client
        .get_identity_manager_client()
        .set_settings(identity_manager::types::Settings {
            device_name: "Client".to_string(),
            is_background_visibility_enabled: true,
            ..Default::default()
        })
        .await
        .context("Failed to set Client settings")?;

    Ok((advertiser, client))
}

/// Returns a default SessionConfig that matches the default authentication policy
/// used by `register_default_service`.
pub fn default_session_config() -> SessionConfig {
    SessionConfig::new(false, None, Some(AuthenticationPolicy::default()))
}

/// Registers a default service with the given ID and authentication policy on the advertiser.
pub async fn register_default_service(
    advertiser: &mut DeviceSimulator,
    service_id: ServiceId,
) -> anyhow::Result<Box<dyn RegisteredService>> {
    let auth_policy = AuthenticationPolicy::default();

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
        .context("Failed to register service on Advertiser")?;

    let _vis = service
        .request_temporary_public_visibility()
        .await
        .context("Failed to request temporary public visibility")?;

    Ok(service)
}

/// Waits for Discovery to find a device with the specific name.
pub async fn wait_for_discovery(
    client: &mut DeviceSimulator,
    service_id: ServiceId,
    target_name: &str,
) -> anyhow::Result<std::sync::Arc<dyn DiscoveredDevice>> {
    let disc_handle = client
        .get_d2d_client()
        .start_discovery(DiscoveryConfig::new(service_id, VisibilityScope::Everyone))
        .await
        .context("Failed to start discovery")?;

    let mut rx = disc_handle.discovered_devices();
    timeout(Duration::from_secs(10), async {
        loop {
            {
                let devices = rx.borrow();
                if let Some(d) =
                    devices.iter().find(|d| d.device_info().name().raw_device_name() == target_name)
                {
                    return Ok::<_, anyhow::Error>(d.clone());
                }
            }
            rx.changed().await.context("Discovery channel closed")?;
        }
    })
    .await
    .context("Timeout waiting for discovery")?
}

/// Handles high-bandwidth authentication on the initiator side.
pub async fn handle_initiator_auth_high(
    auth_res: AuthenticationResult<Box<dyn ClientSession>>,
) -> anyhow::Result<Box<dyn ClientSession>> {
    handle_initiator_auth(auth_res).await
}

pub async fn handle_initiator_auth_small(
    auth_res: AuthenticationResult<Box<dyn ClientSession>>,
) -> anyhow::Result<Box<dyn ClientSession>> {
    handle_initiator_auth(auth_res).await
}

pub async fn handle_initiator_auth(
    auth_res: AuthenticationResult<Box<dyn ClientSession>>,
) -> anyhow::Result<Box<dyn ClientSession>> {
    match auth_res {
        AuthenticationResult::Authenticated { session, .. } => Ok(session),
        AuthenticationResult::PinCodeCompareRequired { pin_compare_handler, .. } => {
            println!(
                "  [Initiator] PIN Required: {}, accepting...",
                pin_compare_handler.pin_code()
            );
            Ok(pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?)
        }
    }
}

/// Handles the responder side of a session and spawns an HTTP event dispatcher for `/hello` and `/upload` paths.
pub async fn handle_responder_session_with_http_dispatcher(
    service: &dyn RegisteredService,
) -> anyhow::Result<Box<dyn ServerSideClientSession>> {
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
            pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?
        }
    };

    // Spawn task to handle HTTP events for this session
    let session_clone = session.box_clone();
    tokio::spawn(async move {
        println!("  [Responder] Monitoring session HTTP events...");
        while let Some(event) = session_clone.client_session_event().await {
            if let ServerSideClientSessionEvent::Http(handler) = event {
                if let Some(request) = handler.take_request() {
                    let path = request.path();
                    println!("  [Responder] Received HTTP request on path: {path}");
                    if path == "/hello" {
                        let res = HttpResponse::builder(StatusCode::ok())
                            .set_body(std::io::Cursor::new(b"server hello".to_vec()))
                            .build();
                        let _ = handler.respond(res).await;
                    } else if path == "/upload" {
                        let res = HttpResponse::builder(StatusCode::ok())
                            .set_body(std::io::Cursor::new(b"received".to_vec()))
                            .build();
                        let _ = handler.respond(res).await;
                    }
                }
            }
        }
    });

    Ok(session)
}

/// Verifies an HTTP request/response exchange on a given session.
pub async fn verify_http_exchange(
    session: &dyn ClientSession,
    path: &str,
    request_body: Vec<u8>,
    expected_response_body: &[u8],
) -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt as _;

    println!("  [Initiator] Sending HTTP request to {path}...");
    let req = HttpRequest::builder(nearby_core::api::HttpMethod::Post, path)
        .set_body(std::io::Cursor::new(request_body))
        .build();
    let mut response = session.send_request(req).await.context("Failed to send HTTP request")?;
    let mut body_bytes = Vec::new();
    if let Some(body) = response.body() {
        body.reader().read_to_end(&mut body_bytes).await.context("Failed to read response body")?;
    }
    assert_eq!(body_bytes, expected_response_body);
    println!("  [Success] Received expected response body from Responder.");
    Ok(())
}

/// Verifies that exactly one WFD group was created across all devices and that every device either created or joined a group.
pub fn verify_wfd_setup(
    initiator: &DeviceSimulator,
    responders: &[&DeviceSimulator],
) -> anyhow::Result<()> {
    let initiator_wfd = initiator.wifi_direct().context("Initiator does not support WFD")?;
    let mut total_create_calls =
        initiator_wfd.create_group_calls.load(std::sync::atomic::Ordering::SeqCst);
    for responder in responders {
        let responder_wfd = responder.wifi_direct().context("Responder does not support WFD")?;
        total_create_calls +=
            responder_wfd.create_group_calls.load(std::sync::atomic::Ordering::SeqCst);
    }

    assert_eq!(
        total_create_calls, 1,
        "Expected exactly 1 WFD group to be created across all devices, but got {total_create_calls}"
    );

    let i_create = initiator_wfd.create_group_calls.load(std::sync::atomic::Ordering::SeqCst);
    let i_connect = initiator_wfd.connect_to_group_calls.load(std::sync::atomic::Ordering::SeqCst);
    assert!(i_create + i_connect > 0, "Expected Initiator to either create or join a WFD group");

    for (id, responder) in responders.iter().enumerate() {
        let responder_wfd = responder.wifi_direct().context("Responder does not support WFD")?;
        let r_create = responder_wfd.create_group_calls.load(std::sync::atomic::Ordering::SeqCst);
        let r_connect =
            responder_wfd.connect_to_group_calls.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            r_create + r_connect > 0,
            "Expected Responder {id} to either create or join a WFD group"
        );
    }

    Ok(())
}

/// Verifies that the WFD group was cleanly torn down on both sides.
pub async fn verify_wfd_teardown(
    client: &DeviceSimulator,
    advertiser: &DeviceSimulator,
) -> anyhow::Result<()> {
    let client_wfd = client.wifi_direct().context("Client does not support WFD")?;
    let advertiser_wfd = advertiser.wifi_direct().context("Advertiser does not support WFD")?;

    let start = std::time::Instant::now();
    loop {
        let client_remove_calls =
            client_wfd.remove_group_calls.load(std::sync::atomic::Ordering::SeqCst);
        let advertiser_remove_calls =
            advertiser_wfd.remove_group_calls.load(std::sync::atomic::Ordering::SeqCst);

        if client_remove_calls + advertiser_remove_calls > 0 {
            println!(
                "  [Success] WFD teardown verified: client_remove_calls={client_remove_calls}, advertiser_remove_calls={advertiser_remove_calls}",
            );
            return Ok(());
        }

        if start.elapsed() > Duration::from_secs(5) {
            anyhow::bail!(
                "Expected at least one side to remove/disconnect the WFD group, but client got {client_remove_calls} and advertiser got {advertiser_remove_calls}"
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Handles the responder side of a session by automatically accepting any PIN challenge and draining events.
pub async fn handle_responder_session(
    service: &dyn RegisteredService,
) -> anyhow::Result<Box<dyn ServerSideClientSession>> {
    println!("  [Responder] Waiting for session...");
    let auth_result = service.next_session().await.context("No session received")?;
    let session = match auth_result {
        ServerAuthenticationResult::Authenticated { session, .. } => session,
        ServerAuthenticationResult::PinCodeCompareRequired { pin_compare_handler, .. } => {
            println!(
                "  [Responder] PIN Required: {}, accepting...",
                pin_compare_handler.pin_code()
            );
            pin_compare_handler.accept().await.map_err(|e| anyhow::anyhow!("{e:?}"))?
        }
    };

    // Spawn task to handle events for this session
    let session_clone = session.box_clone();
    tokio::spawn(async move {
        println!("  [Responder] Monitoring session events...");
        while let Some(_event) = session_clone.client_session_event().await {
            // Drain events
        }
    });

    Ok(session)
}
