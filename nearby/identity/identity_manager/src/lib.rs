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

//! Cross-device identity manager. Supports:
//! 1. Registration of external identity provider.
//! 2. Management of common identity pool for D2DI features.
//! 3. Entry point for authentication functionality in Nearby.

/// Cross-device Identity Manager API for a multi-provider identity model.
pub mod api;
/// Error types for the identity manager crate.
pub mod errors;
/// Data types consumed only by the Nearby core and Codec crates.
pub mod types;

// Internal crate modules:

/// Implementation of Identity Manager with support for encrypted identity.
pub(crate) mod auth;
/// Credential management module.
pub mod credentials;
/// Storage implementations for Identity Manager.
pub mod identity_storage;
pub(crate) mod manager_impl;

#[allow(dead_code)]
pub(crate) const IDENTITY_TAG: &str = "BETO_CORE_IDENTITY";

use crate::errors::IdentityManagerError;
use crypto_provider::CryptoProvider;

/// Retrieves an instance of the identity manager used for verifying and generating
/// credentials, with injected storage dependencies and keystore.
pub fn get_identity_manager_with_storage<C, S, D, K>(
    preferences_storage: S,
    credentials_storage: D,
    keystore: K,
) -> Result<impl api::IdentityManager + api::Authentication, IdentityManagerError>
where
    C: CryptoProvider + Sync + 'static,
    S: storage::PreferenceKeyValueStorage + 'static,
    D: storage::DatabaseStorage + 'static,
    K: keystore::KeyStore<C> + 'static,
{
    manager_impl::IdentityManagerImpl::<C>::new_with_storage(
        preferences_storage,
        credentials_storage,
        keystore,
    )
}

/// Retrieves an instance of the identity manager for testing with isolated in-memory storage.
#[cfg(feature = "test-utils")]
pub fn get_identity_manager_for_test<C>(
) -> Result<impl api::IdentityManager + api::Authentication, IdentityManagerError>
where
    C: CryptoProvider + Sync + 'static,
{
    use crypto_provider::CryptoRng;
    use std::path::PathBuf;
    const UNIQUE_ID_SIZE: usize = 16;
    const UNIQUE_ID_BASE_PATH: &str = "/fake";

    let mut rng = C::CryptoRng::new();
    let mut unique_id_bytes = [0u8; UNIQUE_ID_SIZE];
    rng.fill(&mut unique_id_bytes);
    let unique_id = format!("{:x}", u128::from_le_bytes(unique_id_bytes));

    let pref_path = PathBuf::from(format!("{UNIQUE_ID_BASE_PATH}/preferences_{unique_id}.json"));
    let db_path = PathBuf::from(format!("{UNIQUE_ID_BASE_PATH}/credentials_{unique_id}.db"));

    let pref_storage = storage::get_store(pref_path);
    let db_storage = storage::get_sqlite_database(db_path)?;

    get_identity_manager_with_storage::<C, _, _, _>(
        pref_storage,
        db_storage,
        keystore::DefaultKeyStoreImpl::<C>::default(),
    )
}

#[cfg(test)]
mod tests;
