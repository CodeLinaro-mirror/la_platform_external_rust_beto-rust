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

use crate::credentials::providers::{CredentialProvider, IdentityHandleProvider};
use crate::credentials::temporary::derivation::{
    derive_temporary_credentials, derive_temporary_device_id, DerivedTempCredentials,
};
use crate::credentials::temporary::TemporaryCredential;
use crate::errors::{AuthenticationError, CredentialsError};
use crate::types::{
    CredentialDomain, CredentialDomainKind, IdentityHandle, TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use credential_proto::proto::DeviceIdentityMetaData;
use credential_proto::proto::DiscoveryCredential;
use crypto_provider::ed25519::{Ed25519Provider, PrivateKey, PublicKey};
use crypto_provider::CryptoProvider;
use crypto_provider::CryptoRng;
use ldt_np_adv::{V0IdentityToken, V0Salt};
use protobuf::Serialize as _;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, RwLock, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use unified_protocol_common::VisibilityScope;
use up_adv::credential::{
    fixed::FixedBroadcastCredential,
    metadata,
    standard::{BroadcastCredential, Standard},
};
use up_adv::v0::{identity_hint::IdentityHint, IdentityToken};

const TEMP_CREDENTIAL_LIFETIME_SECS: i64 = 600; // 10 minutes

#[derive(Clone)]
struct KeyPair {
    private_key: PrivateKey,
    public_key: Vec<u8>,
}

#[derive(Clone)]
struct ExpirationTimer {
    start_time: DateTime<Utc>,
    end_time: DateTime<Utc>,
    expiry_instant: Instant,
    reaper_task: Option<Arc<JoinHandle<()>>>,
}

impl ExpirationTimer {
    fn new() -> Self {
        Self {
            start_time: Utc::now(),
            end_time: Utc::now() + ChronoDuration::seconds(TEMP_CREDENTIAL_LIFETIME_SECS),
            expiry_instant: Instant::now()
                + Duration::from_secs(TEMP_CREDENTIAL_LIFETIME_SECS as u64),
            reaper_task: None,
        }
    }
}

impl Drop for ExpirationTimer {
    fn drop(&mut self) {
        if let Some(task) = &self.reaper_task {
            task.abort();
        }
    }
}

enum CredentialState {
    InitiatorPendingDerivation {
        local_key_pair: KeyPair,
    },
    InitiatorComplete {
        local_key_pair: KeyPair,
        derived: DerivedTempCredentials,
        timer: ExpirationTimer,
    },
    ResponderPendingPublicKey {
        derived: DerivedTempCredentials,
        timer: ExpirationTimer,
    },
    ResponderComplete {
        derived: DerivedTempCredentials,
        peer_public_key: Vec<u8>,
        metadata: Option<DeviceIdentityMetaData>,
        timer: ExpirationTimer,
    },
}

struct TempCredentialEntry {
    handle: IdentityHandle,
    state: CredentialState,
}

impl TempCredentialEntry {
    fn is_initiator(&self) -> bool {
        matches!(
            &self.state,
            CredentialState::InitiatorComplete { .. }
                | CredentialState::InitiatorPendingDerivation { .. }
        )
    }

    fn timer(&self) -> Option<&ExpirationTimer> {
        match &self.state {
            CredentialState::InitiatorComplete { timer, .. } => Some(timer),
            CredentialState::ResponderPendingPublicKey { timer, .. } => Some(timer),
            CredentialState::ResponderComplete { timer, .. } => Some(timer),
            CredentialState::InitiatorPendingDerivation { .. } => None,
        }
    }

    fn timer_mut(&mut self) -> Option<&mut ExpirationTimer> {
        match &mut self.state {
            CredentialState::InitiatorComplete { timer, .. } => Some(timer),
            CredentialState::ResponderPendingPublicKey { timer, .. } => Some(timer),
            CredentialState::ResponderComplete { timer, .. } => Some(timer),
            CredentialState::InitiatorPendingDerivation { .. } => None,
        }
    }

    fn derived(&self) -> Option<&DerivedTempCredentials> {
        match &self.state {
            CredentialState::InitiatorComplete { derived, .. } => Some(derived),
            CredentialState::ResponderPendingPublicKey { derived, .. } => Some(derived),
            CredentialState::ResponderComplete { derived, .. } => Some(derived),
            CredentialState::InitiatorPendingDerivation { .. } => None,
        }
    }

    fn local_key_pair(&self) -> Option<&KeyPair> {
        match &self.state {
            CredentialState::InitiatorPendingDerivation { local_key_pair } => Some(local_key_pair),
            CredentialState::InitiatorComplete { local_key_pair, .. } => Some(local_key_pair),
            _ => None,
        }
    }

    fn peer_public_key(&self) -> Option<&[u8]> {
        match &self.state {
            CredentialState::ResponderComplete { peer_public_key, .. } => Some(peer_public_key),
            _ => None,
        }
    }

    fn metadata(&self) -> Option<&DeviceIdentityMetaData> {
        match &self.state {
            CredentialState::ResponderComplete { metadata, .. } => metadata.as_ref(),
            _ => None,
        }
    }
}

/// In-memory provider for temporary credentials.
pub struct TemporaryCredentialProvider<C: CryptoProvider> {
    credentials: Arc<RwLock<HashMap<i64, TempCredentialEntry>>>,
    next_id: AtomicI64,
    change_notifier: watch::Sender<()>,
    broadcast_notifier: broadcast::Sender<VisibilityScope>,
    _phantom: std::marker::PhantomData<C>,
}

impl<C: CryptoProvider + Send + Sync + 'static> Default for TemporaryCredentialProvider<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: CryptoProvider + Send + Sync + 'static> TemporaryCredentialProvider<C> {
    /// Creates a new `TemporaryCredentialProvider`.
    pub fn new() -> Self {
        let (change_notifier, _) = watch::channel(());
        let (broadcast_notifier, _) = broadcast::channel(16);
        Self {
            credentials: Arc::new(RwLock::new(HashMap::new())),
            next_id: AtomicI64::new(1),
            change_notifier,
            broadcast_notifier,
            _phantom: std::marker::PhantomData,
        }
    }

    fn schedule_reaper_for(&self, id: i64, expiry: Instant) -> Arc<JoinHandle<()>> {
        let credentials_weak = Arc::downgrade(&self.credentials);
        let change_notifier = self.change_notifier.clone();

        Arc::new(tokio::spawn(async move {
            tokio::time::sleep_until(expiry).await;

            let mut removed = false;
            if let Some(arc_map) = credentials_weak.upgrade() {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let mut guard = arc_map.write().expect("lock poisoned");
                if guard.remove(&id).is_some() {
                    removed = true;
                }
            }
            if removed {
                log::info!("Reaped expired temporary credential {id}");
                let _ = change_notifier.send(());
            }
        }))
    }

    fn next_credential_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn get_reaper_task(&self, handle: &IdentityHandle) -> Option<Arc<JoinHandle<()>>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");
        guard
            .get(&handle.credential_id)
            .and_then(|entry| entry.timer().and_then(|timer| timer.reaper_task.clone()))
    }

    #[cfg(test)]
    pub fn active_entries_count(&self) -> usize {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");
        guard.len()
    }

    fn insert_entry(&self, state: CredentialState) -> Result<IdentityHandle, CredentialsError> {
        let id = self.next_credential_id();
        let handle = IdentityHandle::new_with_domain(
            id,
            VisibilityScope::Contacts,
            CredentialDomain::Temporary,
            false,
        );

        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut credentials = self.credentials.write().expect("lock poisoned");

        // 1. Insert entry FIRST into the map
        let entry = TempCredentialEntry { handle: handle.clone(), state };
        let _ = credentials.insert(id, entry);

        // 2. If the state contains an ExpirationTimer, automatically start the reaper task!
        if let Some(entry) = credentials.get_mut(&id) {
            if let Some(timer) = entry.timer_mut() {
                let task = self.schedule_reaper_for(id, timer.expiry_instant);
                timer.reaper_task = Some(task);
            }
        }

        Ok(handle)
    }
}

impl<C: CryptoProvider> Drop for TemporaryCredentialProvider<C> {
    fn drop(&mut self) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut map = self.credentials.write().expect("lock poisoned");
        // Drops all entries, triggering their Drop impls to call task.abort()
        map.clear();
    }
}

impl<C: CryptoProvider + Send + Sync + 'static> TemporaryCredential
    for TemporaryCredentialProvider<C>
{
    fn generate_temp_credentials(
        &self,
        parent_handle: Option<IdentityHandle>,
        seed: &[u8],
    ) -> Result<IdentityHandle, CredentialsError> {
        let derived = derive_temporary_credentials::<C>(seed)?;

        let handle = if let Some(parent) = parent_handle {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut credentials = self.credentials.write().expect("lock poisoned");
            if let Some(entry) = credentials.get_mut(&parent.credential_id) {
                match &entry.state {
                    CredentialState::InitiatorPendingDerivation { local_key_pair } => {
                        entry.state = CredentialState::InitiatorComplete {
                            local_key_pair: local_key_pair.clone(),
                            derived,
                            timer: ExpirationTimer::new(),
                        };
                        if let Some(timer) = entry.timer_mut() {
                            let task = self
                                .schedule_reaper_for(parent.credential_id, timer.expiry_instant);
                            timer.reaper_task = Some(task);
                        }
                        parent
                    }
                    _ => return Err(CredentialsError::InvalidCredentialMaterial),
                }
            } else {
                return Err(CredentialsError::CredentialNotFound);
            }
        } else {
            self.insert_entry(CredentialState::ResponderPendingPublicKey {
                derived,
                timer: ExpirationTimer::new(),
            })?
        };

        let _ = self.change_notifier.send(());
        let _ = self.broadcast_notifier.send(VisibilityScope::Contacts);

        Ok(handle)
    }

    fn generate_temp_signing_key_pair(
        &self,
    ) -> Result<(IdentityHandle, Vec<u8>), CredentialsError> {
        let private_key = PrivateKey::generate::<C::Ed25519>();
        let public_key = private_key.derive_public_key::<C::Ed25519>();

        let raw_public_key = public_key.into_bytes().to_vec();
        let local_key_pair = KeyPair { private_key, public_key: raw_public_key.clone() };

        let handle =
            self.insert_entry(CredentialState::InitiatorPendingDerivation { local_key_pair })?;

        Ok((handle, raw_public_key))
    }

    fn attach_public_key_with_metadata(
        &self,
        handle: &IdentityHandle,
        public_key: &[u8],
        metadata: Option<DeviceIdentityMetaData>,
    ) -> Result<(), crate::errors::AuthenticationError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut credentials = self.credentials.write().expect("lock poisoned");

        if let Some(entry) = credentials.get_mut(&handle.credential_id) {
            match &entry.state {
                CredentialState::ResponderPendingPublicKey { derived, timer } => {
                    entry.state = CredentialState::ResponderComplete {
                        derived: derived.clone(),
                        peer_public_key: public_key.to_vec(),
                        metadata,
                        timer: timer.clone(),
                    };
                    let _ = self.change_notifier.send(());
                    Ok(())
                }
                _ => Err(AuthenticationError::CredentialsError(
                    CredentialsError::InvalidCredentialMaterial,
                )),
            }
        } else {
            Err(AuthenticationError::CredentialsError(CredentialsError::CredentialNotFound))
        }
    }

    fn sign(
        &self,
        handle: &IdentityHandle,
        data: &[u8],
    ) -> Result<Vec<u8>, crate::errors::AuthenticationError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let credentials = self.credentials.read().expect("lock poisoned");

        if let Some(entry) = credentials.get(&handle.credential_id) {
            let local_kp = match &entry.state {
                CredentialState::InitiatorPendingDerivation { local_key_pair } => {
                    Some(local_key_pair)
                }
                CredentialState::InitiatorComplete { local_key_pair, .. } => Some(local_key_pair),
                _ => None,
            };
            if let Some(kp) = local_kp {
                let signature = kp.private_key.sign::<C::Ed25519>(data);
                Ok(signature.to_bytes().to_vec())
            } else {
                Err(AuthenticationError::SigningKeyNotFound)
            }
        } else {
            Err(AuthenticationError::CredentialsError(CredentialsError::CredentialNotFound))
        }
    }

    fn get_broadcast_credential(
        &self,
        handle: &IdentityHandle,
    ) -> Result<BroadcastCredential, CredentialsError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");

        let entry = guard.get(&handle.credential_id).ok_or(CredentialsError::CredentialNotFound)?;
        let derived = entry.derived().ok_or(CredentialsError::InvalidCredentialMaterial)?;
        Ok(BroadcastCredential::new(
            derived.key_seed,
            IdentityToken::from(derived.identity_token),
            IdentityHint::from_byte(derived.identity_hint),
        ))
    }
}

impl<C: CryptoProvider + Send + Sync + 'static> CredentialProvider
    for TemporaryCredentialProvider<C>
{
    fn get_broadcast_credentials(
        &self,
        visibility: &VisibilityScope,
    ) -> Result<Vec<BroadcastCredential>, CredentialsError> {
        if visibility != &VisibilityScope::Contacts {
            return Ok(Vec::new());
        }

        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");

        let mut results = Vec::new();
        for entry in guard.values() {
            if let Some(derived) = entry.derived() {
                results.push(BroadcastCredential::new(
                    derived.key_seed,
                    IdentityToken::from(derived.identity_token),
                    IdentityHint::from_byte(derived.identity_hint),
                ));
            }
        }
        Ok(results)
    }

    fn get_broadcast_credential_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<BroadcastCredential, CredentialsError> {
        self.get_broadcast_credential(handle)
    }

    fn get_fixed_broadcast_credential_with_salt_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<(FixedBroadcastCredential, V0Salt), CredentialsError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");
        let entry = guard.get(&handle.credential_id).ok_or(CredentialsError::CredentialNotFound)?;
        let derived = entry.derived().ok_or(CredentialsError::InvalidCredentialMaterial)?;

        // We don't track consumed salts for temporary credentials because they are short-lived,
        // so salt reuse privacy risks are negligible.
        let mut salt_bytes = [0u8; 2];
        let mut rng = C::CryptoRng::new();
        rng.fill(&mut salt_bytes);
        let salt = V0Salt::from(salt_bytes);
        let cred = FixedBroadcastCredential::new(
            derived.key_seed,
            V0IdentityToken::from(derived.identity_token_v0),
        );
        Ok((cred, salt))
    }

    fn get_primary_discovery_credentials(
        &self,
    ) -> Result<Vec<DiscoveryCredential>, CredentialsError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");

        let mut results = Vec::new();
        for entry in guard.values() {
            if let Some(derived) = entry.derived() {
                let mut metadata = entry.metadata().cloned().unwrap_or_else(|| {
                    let mut m = DeviceIdentityMetaData::default();
                    m.set_device_name(TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME.to_string());
                    m
                });
                let device_id =
                    derive_temporary_device_id::<C>(&derived.key_seed, entry.is_initiator())?;
                metadata.set_device_id(device_id);

                let metadata_bytes = metadata
                    .serialize()
                    .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;
                let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&derived.key_seed);
                let encrypted_metadata_bytes_v1 = metadata::encrypt_metadata::<C, Standard>(
                    &hkdf,
                    IdentityToken::from(derived.identity_token),
                    metadata_bytes.as_slice(),
                );

                let mut proto = DiscoveryCredential::new();
                proto.set_id(entry.handle.credential_id);
                proto.set_encrypted_metadata_bytes_v1(encrypted_metadata_bytes_v1);
                proto.set_key_seed(derived.key_seed.to_vec());
                if let Some(timer) = entry.timer() {
                    proto.set_start_time_millis(timer.start_time.timestamp_millis());
                    proto.set_end_time_millis(timer.end_time.timestamp_millis());
                }
                proto.set_identity_token_short_salt_adv_hmac_key_v1(derived.short_hmac.to_vec());
                proto.set_identity_token_extended_salt_adv_hmac_key_v1(
                    derived.extended_hmac.to_vec(),
                );
                proto.set_identity_token_hmac_key_v0(derived.v0_hmac.to_vec());
                if let Some(peer_pk) = entry.peer_public_key() {
                    proto.set_connection_signature_verification_key(peer_pk.to_vec());
                }
                proto.set_visibility_scope(credential_proto::proto::VisibilityScope::ContactsGroup);
                proto.set_credential_version(3);
                proto.set_identity_hint(derived.identity_hint as i32);
                results.push(proto);
            }
        }
        Ok(results)
    }

    fn subscribe_broadcast_credential_changes(&self) -> broadcast::Receiver<VisibilityScope> {
        self.broadcast_notifier.subscribe()
    }

    fn subscribe_remote_discovery_credential_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.change_notifier.subscribe()
    }
}

impl<C: CryptoProvider + Send + Sync + 'static> IdentityHandleProvider
    for TemporaryCredentialProvider<C>
{
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let guard = self.credentials.read().expect("lock poisoned");
        guard.get(&id).map(|e| e.handle.clone())
    }
}
