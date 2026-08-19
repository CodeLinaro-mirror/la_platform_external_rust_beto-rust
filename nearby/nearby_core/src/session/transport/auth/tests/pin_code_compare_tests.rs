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

use super::super::pin_code_compare::*;
use crypto_provider_default::CryptoProviderImpl;

#[test]
fn test_generate_nonce() {
    let nonce1 = generate_nonce();
    let nonce2 = generate_nonce();
    assert_eq!(nonce1.len(), 16);
    assert_eq!(nonce2.len(), 16);
    assert_ne!(nonce1, nonce2);
}

#[test]
fn test_calculate_commitment() {
    let tls_binder = b"test_tls_binder";
    let responder_nonce = b"test_responder_nonce";
    let commitment1 = calculate_commitment::<CryptoProviderImpl>(tls_binder, responder_nonce);
    let commitment2 = calculate_commitment::<CryptoProviderImpl>(tls_binder, responder_nonce);

    assert_eq!(commitment1.len(), 32);
    assert_eq!(commitment1, commitment2);

    let different_nonce = b"diff_responder_nonce";
    let commitment3 = calculate_commitment::<CryptoProviderImpl>(tls_binder, different_nonce);
    assert_ne!(commitment1, commitment3);
}

#[test]
fn test_derive_pin() {
    let tls_binder = b"test_tls_binder";
    let initiator_nonce = b"test_initiator_nonce";
    let responder_nonce = b"test_responder_nonce";

    let pin1 = derive_pin::<CryptoProviderImpl>(tls_binder, initiator_nonce, responder_nonce);
    let pin2 = derive_pin::<CryptoProviderImpl>(tls_binder, initiator_nonce, responder_nonce);

    assert_eq!(pin1.len(), 6);
    assert_eq!(pin1, pin2);

    // Pin should be digits only
    assert!(pin1.chars().all(|c| c.is_ascii_digit()));

    let different_initiator_nonce = b"diff_initiator_nonce";
    let pin3 =
        derive_pin::<CryptoProviderImpl>(tls_binder, different_initiator_nonce, responder_nonce);
    assert_ne!(pin1, pin3);
}
