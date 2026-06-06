// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::fused_discovery_engine::device_state::DiscoveredDeviceInfo;
use crate::fused_discovery_engine::discovery_engine_request::Priority::LowLatency;
use crate::fused_discovery_engine::discovery_engine_request::{NearbyMedium, Priority};
use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::scan_controller::discovery_credential::{DiscoveryCredential, DiscoveryCredentialV0};
use crate::scan_controller::scan_controller_impl::ScanControllerImpl;
use crate::scan_controller::{
    DiscoveryEvent, MockScanControllerCallback, ScanController, ScanOptions,
};
use crate::scan_provider::{
    Connectable, Discovered, MockScanProvider, ScanCallback, ScanEvent, ScanId, ScanProvider,
};
use crypto_provider_default::CryptoProviderImpl;
use ldt_np_adv::{V0IdentityToken, V0_IDENTITY_TOKEN_LEN};
use mockall::predicate::always;
use np_adv::credential::matched::{MatchedCredential, MetadataMatchedCredential};
use np_adv::credential::v0::V0;
use serde::{Deserialize, Serialize};
use std::cmp::PartialEq;
use std::panic;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::time::{sleep, Duration};

#[rustfmt::skip]
fn get_encrypted_adv_v0() -> Vec<u8> {
    Vec::from([
        0x04, // version header
        0x22, 0x22, // salt
        // ciphertext for metadata key & tx_power DE
        0xD8, 0x22, 0x12, 0xEF, 0x16, 0xDB, 0xF8, 0x72, 0xF2, 0xA3, 0xA7,
        0xC0, 0xFA, 0x52, 0x48, 0xEC
    ])
}

const ALICE_NAME: &str = "Alice";
const ALICE_EMAIL: &str = "alice@gmail.com";
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct IdentityMetadata {
    name: String,
    email: String,
}

impl IdentityMetadata {
    /// Serialize this identity metadata to a JSON byte-string.
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("serialization should always succeed")
    }
    /// Attempt to deserialize identity metadata from a JSON byte-string.
    fn try_from_bytes(serialized: &[u8]) -> Option<Self> {
        serde_json::from_slice(serialized).ok()
    }
}
fn get_credential_v0() -> DiscoveryCredential {
    let key_seed = [0x11_u8; 32];
    let identity_token = V0IdentityToken::from([0x33; V0_IDENTITY_TOKEN_LEN]);
    let hkdf = np_hkdf::NpKeySeedHkdf::<CryptoProviderImpl>::new(&key_seed);
    let identity_token_hmac = hkdf
        .v0_identity_token_hmac_key()
        .calculate_hmac::<CryptoProviderImpl>(&identity_token.bytes());

    // Serialize and encrypt some identity metadata (sender-side)
    let sender_metadata = IdentityMetadata {
        name: ALICE_NAME.to_string(),
        email: crate::scan_controller::v0_adv_decoder_tests::ALICE_NAME.to_string(),
    };
    let sender_metadata_bytes: Vec<u8> = sender_metadata.to_bytes();
    let metadata_matched_cred = MetadataMatchedCredential::<Vec<u8>>::encrypt_from_plaintext::<
        V0,
        CryptoProviderImpl,
    >(&hkdf, identity_token, &sender_metadata_bytes);

    DiscoveryCredential::V0(DiscoveryCredentialV0 {
        key_seed,
        expected_identity_token_hmac: identity_token_hmac,
        encrypted_metadata: metadata_matched_cred.fetch_encrypted_metadata().unwrap(),
    })
}

struct ScanProviderImpl {
    update_event_tx: UnboundedSender<Priority>,
}

impl ScanProvider for ScanProviderImpl {
    fn update(&self, priority: Priority) {
        self.update_event_tx.send(priority).unwrap();
    }
}

/// Fail the test whenever panic happens, even not in the main thread.
fn fail_when_panic() {
    let orig_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        // invoke the default handler and exit the process
        orig_hook(panic_info);
        panic!("panic in test.");
    }));
}

#[tokio::test]
async fn on_update() {
    let (update_event_tx, mut update_event_rx) = unbounded_channel();
    let scan_provider = ScanProviderImpl { update_event_tx };
    let priority = LowLatency;
    let controller = ScanControllerImpl::new(Box::new(MockScanControllerCallback::new()));
    controller.add_provider(NearbyMedium::Ble, Box::new(scan_provider));
    controller.update_scan(ScanOptions::new(priority, Vec::from([NearbyMedium::Ble])));
    let expected_priority = update_event_rx.recv().await.unwrap();
    assert_eq!(LowLatency, expected_priority);
}

#[tokio::test]
async fn on_update_mock() {
    let mut scan_provider = MockScanProvider::new();
    let _ = scan_provider.expect_update().with(always()).times(1).return_const(());
    let priority = LowLatency;
    let controller = ScanControllerImpl::new(Box::new(MockScanControllerCallback::new()));
    controller.add_provider(NearbyMedium::Ble, Box::new(scan_provider));
    controller.update_scan(ScanOptions::new(priority, Vec::from([NearbyMedium::Ble])));
    // yield the runtime to the mock for verification.
    sleep(Duration::from_millis(1)).await;
}

fn match_discovery_event(event: &DiscoveryEvent) -> bool {
    let decrypted_metadata = [
        123, 34, 110, 97, 109, 101, 34, 58, 34, 65, 108, 105, 99, 101, 34, 44, 34, 101, 109, 97,
        105, 108, 34, 58, 34, 65, 108, 105, 99, 101, 34, 125,
    ]
    .to_vec();
    let device_name = String::from("device name");
    let dedup_hint = vec![0x01];
    let endpoint_id = EndpointId::try_from((
        dedup_hint.clone(),
        device_name.as_str(),
        std::marker::PhantomData::<CryptoProviderImpl>,
    ))
    .unwrap();
    let expected_device_info = DiscoveredDeviceInfo {
        tx_power: Some(3),
        device_name,
        endpoint_id,
        decrypted_metadata,
        ..Default::default()
    };
    match event {
        DiscoveryEvent::Discovered(_, device_info) => *device_info == expected_device_info,
        _ => false,
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn on_discovered() {
    fail_when_panic();

    let mut controller_callback = MockScanControllerCallback::new();
    let _expectation = controller_callback
        .expect_on_scan_controller_event()
        .withf(match_discovery_event)
        .times(1)
        .return_const(());
    let controller = ScanControllerImpl::new(Box::new(controller_callback));
    controller.add_provider(NearbyMedium::Ble, Box::new(MockScanProvider::new()));

    let discovered = Discovered {
        scan_id: ScanId { id: 1 },
        medium: NearbyMedium::Ble,
        connectable: Connectable::BleConnectable,
        advertisement_contents: get_encrypted_adv_v0(),
        ..Default::default()
    };
    let scan_event = ScanEvent::Discovered(discovered);

    controller.update_credentials([get_credential_v0()].to_vec());
    controller.on_scan_event(scan_event);
    sleep(Duration::from_millis(1)).await;
}
