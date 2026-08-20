// Copyright 2026 Google LLC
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

#![allow(clippy::unwrap_used)]

#[cfg(test)]
mod tests {
    use crate::credentials::providers::{CredentialProvider, IdentityHandleProvider};
    use crate::credentials::temporary::derivation::derive_temporary_credentials;
    use crate::credentials::temporary::provider::TemporaryCredentialProvider;
    use crate::credentials::temporary::TemporaryCredential;
    use crate::types::CredentialDomain;
    use crypto_provider::ed25519::{PublicKeyImpl as _, SignatureImpl as _};
    use crypto_provider::CryptoProvider;
    use crypto_provider_default::CryptoProviderImpl;
    use std::sync::Arc;
    use std::time::Duration;
    use unified_protocol_common::VisibilityScope;

    type C = CryptoProviderImpl;

    #[test]
    fn test_derivation() {
        let seed = b"test_seed_for_temporary_credentials";
        let derived1 = derive_temporary_credentials::<C>(seed).unwrap();
        let derived2 = derive_temporary_credentials::<C>(seed).unwrap();

        assert_eq!(derived1, derived2);
        assert_ne!(derived1.key_seed, [0u8; 32]);
        assert_ne!(derived1.identity_token, [0u8; 16]);
        assert_ne!(derived1.identity_token_v0, [0u8; 14]);
        assert_ne!(derived1.v0_hmac, [0u8; 32]);
        assert_eq!(derived1.identity_hint & 0x0F, 0x03);
    }

    #[tokio::test]
    async fn test_provider_lifecycle() {
        let provider = TemporaryCredentialProvider::<C>::new();
        let mut rx = provider.subscribe_remote_discovery_credential_changes();

        // 1. Generate signing key pair (Alice/Originator)
        let (handle, public_key) = provider.generate_temp_signing_key_pair().unwrap();
        assert_eq!(handle.domain, CredentialDomain::Temporary);
        assert_eq!(handle.visibility_scope, VisibilityScope::Contacts);
        assert!(!public_key.is_empty());

        // 2. Generate credentials from seed (Alice associates derived materials)
        let seed = b"shared_secret_seed";
        let handle2 = provider.generate_temp_credentials(Some(handle.clone()), seed).unwrap();
        assert_eq!(handle, handle2);

        // Verify notification
        assert!(rx.changed().await.is_ok());

        // Verify active entries
        assert_eq!(provider.active_entries_count(), 1);

        // 3. Responder (Bob) generates credentials from same seed
        let provider_bob = TemporaryCredentialProvider::<C>::new();
        let mut rx_bob = provider_bob.subscribe_remote_discovery_credential_changes();
        let handle_bob = provider_bob.generate_temp_credentials(None, seed).unwrap();
        assert_eq!(handle_bob.domain, CredentialDomain::Temporary);

        assert!(rx_bob.changed().await.is_ok());

        // Bob attaches Alice's public key
        provider_bob.attach_public_key_with_metadata(&handle_bob, &public_key, None).unwrap();
        assert!(rx_bob.changed().await.is_ok());
    }

    #[tokio::test]
    async fn test_reaper() {
        tokio::time::pause();

        let provider = TemporaryCredentialProvider::<C>::new();
        let mut rx = provider.subscribe_remote_discovery_credential_changes();

        let seed = b"short_lived_seed";
        let _handle = provider.generate_temp_credentials(None, seed).unwrap();

        // Verify it is active
        assert_eq!(provider.active_entries_count(), 1);

        assert!(rx.changed().await.is_ok()); // Notification for generation

        // Advance time just past the 600s lifetime
        tokio::time::advance(Duration::from_millis(600_001)).await;

        // Verify we got a notification for reap
        assert!(rx.changed().await.is_ok());

        // Verify it is reaped
        assert_eq!(provider.active_entries_count(), 0);
    }

    #[tokio::test]
    async fn test_cancellation_on_drop() {
        tokio::time::pause();

        let provider = TemporaryCredentialProvider::<C>::new();
        let seed = b"test_seed_for_drop_cancellation";
        let handle = provider.generate_temp_credentials(None, seed).unwrap();

        let task_handle = provider.get_reaper_task(&handle).unwrap();
        assert!(!task_handle.is_finished());

        drop(provider);
        tokio::task::yield_now().await;

        assert!(task_handle.is_finished());
        let join_handle = Arc::try_unwrap(task_handle).map_err(|_| "Arc still shared").unwrap();
        assert!(join_handle.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn test_sign_verify() {
        let provider = TemporaryCredentialProvider::<C>::new();

        let (handle, public_key) = provider.generate_temp_signing_key_pair().unwrap();

        let message = b"hello nearby";
        let signature_bytes = provider.sign(&handle, message).unwrap();
        assert!(!signature_bytes.is_empty());

        let raw_pub_key: [u8; 32] = public_key.try_into().unwrap();
        let pub_key = <<C as CryptoProvider>::Ed25519 as crypto_provider::ed25519::Ed25519Provider>::PublicKey::from_bytes(&raw_pub_key).unwrap();

        let raw_sig: [u8; 64] = signature_bytes.try_into().unwrap();
        let sig = <<C as CryptoProvider>::Ed25519 as crypto_provider::ed25519::Ed25519Provider>::Signature::from_bytes(&raw_sig);

        assert!(pub_key.verify_strict(message, &sig).is_ok());
    }

    #[tokio::test]
    async fn test_credential_provider_trait() {
        let provider = TemporaryCredentialProvider::<C>::new();

        // 1. Initially empty checks
        assert!(provider.get_broadcast_credentials(&VisibilityScope::Contacts).unwrap().is_empty());
        assert!(provider.get_primary_discovery_credentials().unwrap().is_empty());
        assert!(provider.get_identity_handle_from_id(999).is_none());

        // 2. Generate Initiator (Alice) signing key pair + temp credentials
        let (handle_alice, _) = provider.generate_temp_signing_key_pair().unwrap();
        let seed = b"shared_secret_seed_for_credential_provider";
        let handle = provider.generate_temp_credentials(Some(handle_alice.clone()), seed).unwrap();
        assert_eq!(handle_alice, handle);

        assert_eq!(
            provider.get_identity_handle_from_id(handle.credential_id),
            Some(handle.clone())
        );
        let alice_v1_cred = provider.get_broadcast_credential(&handle).unwrap();
        assert_eq!(
            alice_v1_cred.key_seed,
            derive_temporary_credentials::<C>(seed).unwrap().key_seed
        );

        // Check get_broadcast_credentials filtering
        assert!(provider.get_broadcast_credentials(&VisibilityScope::Family).unwrap().is_empty());
        let v1_creds = provider.get_broadcast_credentials(&VisibilityScope::Contacts).unwrap();
        assert_eq!(v1_creds.len(), 1);

        // Check get_primary_discovery_credentials
        let disc_creds = provider.get_primary_discovery_credentials().unwrap();
        assert_eq!(disc_creds.len(), 1);
        let disc_cred = disc_creds.first().unwrap();
        assert_eq!(disc_cred.id(), handle.credential_id);
        assert_eq!(
            disc_cred.identity_token_hmac_key_v0(),
            derive_temporary_credentials::<C>(seed).unwrap().v0_hmac
        );

        // Test V0 broadcast credential
        let (v0_cred, salt1) =
            provider.get_fixed_broadcast_credential_with_salt_by_handle(&handle).unwrap();
        assert_eq!(v0_cred.key_seed, derive_temporary_credentials::<C>(seed).unwrap().key_seed);
        assert_eq!(
            v0_cred.identity_token.bytes(),
            derive_temporary_credentials::<C>(seed).unwrap().identity_token_v0
        );

        let (_, salt2) =
            provider.get_fixed_broadcast_credential_with_salt_by_handle(&handle).unwrap();
        assert_ne!(salt1.bytes(), salt2.bytes()); // Should generate different salts

        // 3. Generate Responder (Bob) temp credentials
        let provider_bob = TemporaryCredentialProvider::<C>::new();
        let handle_bob = provider_bob.generate_temp_credentials(None, seed).unwrap();

        assert_eq!(
            provider_bob.get_identity_handle_from_id(handle_bob.credential_id),
            Some(handle_bob.clone())
        );
        let bob_v1_cred = provider_bob.get_broadcast_credential(&handle_bob).unwrap();
        assert_eq!(bob_v1_cred.key_seed, derive_temporary_credentials::<C>(seed).unwrap().key_seed);

        // Check Bob's broadcast credentials
        let v1_creds_bob =
            provider_bob.get_broadcast_credentials(&VisibilityScope::Contacts).unwrap();
        assert_eq!(v1_creds_bob.len(), 1);

        // Check Bob's discovery credentials
        let disc_creds_bob = provider_bob.get_primary_discovery_credentials().unwrap();
        assert_eq!(disc_creds_bob.len(), 1);
        assert_eq!(disc_creds_bob.first().unwrap().id(), handle_bob.credential_id);

        let key_seed = derive_temporary_credentials::<C>(seed).unwrap().key_seed;
        let expected_alice_dev_id =
            crate::credentials::temporary::derivation::derive_temporary_device_id::<C>(
                &key_seed, true,
            )
            .unwrap();
        let expected_bob_dev_id =
            crate::credentials::temporary::derivation::derive_temporary_device_id::<C>(
                &key_seed, false,
            )
            .unwrap();

        assert_ne!(expected_alice_dev_id, expected_bob_dev_id);
    }
}
