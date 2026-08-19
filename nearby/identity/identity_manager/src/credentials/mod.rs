// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Cryptographic credential management for the Identity Manager.
//!
//! This module is the central subsystem responsible for the lifecycle, storage, retrieval,
//! and orchestration of cryptographic materials used to encode/decode advertisements (via
//! `Codec`) and authenticate remote connections (via
//! `Authenticator`).
//!
//! # Architecture Overview
//!
//! Credential management is structured around a decoupled, domain-driven architecture to keep
//! different credential lifetimes and storage concerns segregated:
//!
//! * `identity`: Manages permanent credentials linked to identity providers (e.g., Google
//!   accounts). This covers own/broadcast credentials, shared contact credentials (frequent/on-demand
//!   contacts), and salt tracking.
//! * `temporary`: Manages short-lived or out-of-band ephemeral credentials, connection signing
//!   keys, and parent-child handle tracking.
//! * `saved_devices`: Manages persistent, secure-element paired device records (SDRs) and RPK
//!   signatures.
//!
//! # Main Components
//!
//! * `credential_manager`: Defines the `CredentialManager`
//!   trait, which is the top-level orchestrator. It coordinates caches, handles change subscriptions,
//!   and resolves identity handles.
//! * `credential_manager_impl`: Implements the orchestrator
//!   (`CredentialManagerImpl`) by composing the various
//!   domain providers.
//! * `providers`: Defines the decoupled provider traits (`CredentialProvider`,
//!   `IdentityCredentialProvider`, `TlsAuthProvider`,
//!   and `IdentityHandleProvider`) implemented by the domain-specific
//!   submodules.
//! * `lazy_book`: Provides `LazyDiscoveryCredentialBook`,
//!   an on-demand database-backed credential book used to scan for larger scopes (such as all contacts)
//!   without reading all records into memory at once.
//! * `utils`: Helper functions for cryptographic operations, encryption, and credential parsing.
//!
//! # Cache & Subscription Management
//!
//! To optimize performance, `CredentialManagerImpl` caches precalculated credential books
//! (using [`PrecalculatedOwnedCredentialBookWithId`](up_adv::credential::book::PrecalculatedOwnedCredentialBookWithId))
//! for both the primary (high-priority/background) credentials and frequently accessed contact credentials.
//!
//! When credentials are updated (e.g., synchronizing remote credentials from the cloud), the respective
//! provider notifies the manager via watch channels. The manager then invalidates its caches and broadcasts
//! the updates to upstream listeners (like the advertising loop).

#![allow(dead_code, unused_imports)]

/// Lazy-loading database-backed credential books to optimize memory usage.
pub mod lazy_book;

/// Helper functions for cryptographic operations, encryption, and credential parsing.
mod utils;

/// Long-lived identity credentials associated with identity providers (e.g., Google accounts).
pub(crate) mod identity;

/// Saved device records (SDR) and associated domain provider implementations.
pub(crate) mod saved_devices;

/// Ephemeral short-lived credentials associated with an out-of-band discovery mechanism and associated domain provider implementations..
pub(crate) mod temporary;

/// Definition of the core `CredentialManager` orchestrator trait.
pub(crate) mod credential_manager;

/// Implementation of `CredentialManager` coordinating multiple domain providers and caching.
pub(crate) mod credential_manager_impl;

/// Interfaces/traits (`CredentialProvider`, `IdentityCredentialProvider`, `TlsAuthProvider`, etc.) implemented by domain-specific providers.
pub(crate) mod providers;

/// Represents metadata encrypted into a byte array, paired with a credential ID.
pub type EncryptedMetadata = up_adv::credential::matched::MatchedCredentialWithId<Vec<u8>>;

/// The length of the key seed used for encrypting and decrypting credentials.
pub const KEY_SEED_LEN: usize = 32;
