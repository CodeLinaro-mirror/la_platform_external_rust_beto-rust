// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use super::manager_impl_tests::{register_test_identity_provider, test_env, TestEnv};
use crate::{
    api::Authentication, credentials::credential_manager::CredentialManager, types::IdentityHandle,
};
use chrono::Utc;
use credential_proto::proto::{
    BroadcastCredential, BroadcastCredentials, DiscoveryCredential, LocalCredentialBook,
    VisibilityScope as ProtoVisibilityScope,
};
use rstest::*;
use serial_test::serial;
use unified_protocol_common::{ProviderName, VisibilityScope};

#[rstest]
#[tokio::test]
#[serial]
async fn test_authenticator_sign_pipes_active_credential(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();

    // Register the identity provider which will have the mocked expect_sign
    let (_, _) = register_test_identity_provider(provider_name.clone(), test_env).await;

    let handle = IdentityHandle::new(
        12345, // credential_id
        provider_name.clone(),
        VisibilityScope::SelfScope,
    );
    let data = b"test_data";

    let signature = test_env.identity_manager.sign(&handle, data);
    assert_eq!(signature.unwrap(), vec![1, 2, 3]);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_identity_proof(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();
    let mut broadcast_credential = BroadcastCredential::new();
    broadcast_credential.set_id(12345);
    broadcast_credential.set_key_seed(vec![0; 32]);
    broadcast_credential.set_start_time_millis(now);
    broadcast_credential.set_end_time_millis(now + 1000 * 60);

    let mut discovery_credential = DiscoveryCredential::new();
    discovery_credential.set_id(12345);
    discovery_credential.set_key_seed(vec![0; 32]);
    discovery_credential.set_visibility_scope(ProtoVisibilityScope::SelfGroup);

    let mut local_book = LocalCredentialBook::new();
    let mut self_creds = BroadcastCredentials::new();
    self_creds.broadcast_credentials_mut().push(broadcast_credential);
    self_creds.converted_discovery_credentials_mut().push(discovery_credential.clone());
    let _ = local_book
        .local_credentials_mut()
        .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);

    test_env.credential_manager.save_primed_credentials(&provider_name, local_book).unwrap();
    test_env
        .credential_manager
        .update_remote_credentials(&provider_name, vec![discovery_credential])
        .unwrap();

    let handle = IdentityHandle::new(
        12345, // credential_id
        provider_name.clone(),
        VisibilityScope::SelfScope,
    );

    let proof = test_env.identity_manager.get_identity_proof(&handle);
    assert!(proof.is_ok(), "expected OK, got {proof:?}");
}
