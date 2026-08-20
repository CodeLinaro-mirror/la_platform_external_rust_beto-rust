// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Traits defining credential books. These are used in the deserialization path to provide
//! the credentials to try for either advertisement version.
//! See [`CredentialBookBuilder`] for batteries-included implementations.

use crate::credential::fixed::{Fixed, FixedDiscoveryCryptoMaterial};
use crate::credential::source::{CredentialSource, SliceCredentialSource};
use crate::credential::standard::{
    DiscoveryCryptoMaterial, MicExtendedSaltSectionIdentityResolutionMaterial,
    MicExtendedSaltSectionVerificationMaterial, MicShortSaltSectionIdentityResolutionMaterial,
    MicShortSaltSectionVerificationMaterial, Standard,
};
use crate::credential::DiscoveryMetadataCryptoMaterial;
use crate::credential::MatchableCredential;
use crate::credential::MatchedCredential;
use crate::credential::ProtocolVersion;
use crate::v0::identity_hint::IdentityHint;
use core::{
    borrow::Borrow,
    iter::{Chain, Map},
    marker::PhantomData,
};
use crypto_provider::CryptoProvider;

#[cfg(any(feature = "alloc", test))]
extern crate alloc;

#[cfg(any(feature = "alloc", test))]
use crate::credential::ReferencedMatchedCredential;
#[cfg(any(feature = "alloc", test))]
use alloc::vec::Vec;
use itertools::chain;

/// A collection of credentials to try when attempting to deserialize
/// advertisements of either advertisement version which is
/// valid for the given lifetime.
pub trait CredentialBook<'a>
where
    Self: 'a,
{
    /// The type of the matched credentials for the credentials
    /// held within this credential-book. May lend from the credential-book.
    type Matched: MatchedCredential;

    /// The type of Fixed crypto-materials yielded by this credential-book.
    type FixedCrypto: FixedDiscoveryCryptoMaterial;

    /// The type of Standard crypto-materials yielded by this credential-book.
    type StandardCrypto: DiscoveryCryptoMaterial;

    /// The iterator type returned from [`CredentialBook#fixed_iter()`],
    /// which yields `(crypto-material, match_data)` pairs.
    /// This is a lending iterator which may borrow things from `self`.
    type FixedIterator: Iterator<Item = (Self::FixedCrypto, Self::Matched)>;

    /// The iterator type returned from [`CredentialBook#standard_iter()`],
    /// which yields `(crypto-material, match_data)` pairs.
    /// This is a lending iterator which may borrow things from `self`.
    type StandardIterator: Iterator<Item = (Self::StandardCrypto, Self::Matched)>;

    /// Returns an iterator over Fixed credentials in this credential book.
    fn fixed_iter(&'a self) -> Self::FixedIterator;

    /// Returns an iterator over Standard credentials in this credential book.
    fn standard_iter(&'a self) -> Self::StandardIterator;
}

impl<'a, T> CredentialBook<'a> for &'a T
where
    T: CredentialBook<'a>,
{
    type Matched = T::Matched;
    type FixedCrypto = T::FixedCrypto;
    type StandardCrypto = T::StandardCrypto;
    type FixedIterator = T::FixedIterator;
    type StandardIterator = T::StandardIterator;

    fn fixed_iter(&'a self) -> Self::FixedIterator {
        (*self).fixed_iter()
    }

    fn standard_iter(&'a self) -> Self::StandardIterator {
        (*self).standard_iter()
    }
}

/// Convenient marker struct for building credential-books with
/// some given match-data type.
pub struct CredentialBookBuilder<M: MatchedCredential> {
    _marker: PhantomData<M>,
}

impl<M: MatchedCredential> CredentialBookBuilder<M> {
    /// Constructs a [`CachedSliceCredentialBook`] from the given slices of discovery credentials,
    /// populating its internal buffers of cached credential crypto-materials for up to the
    /// given number of credentials in each version (up to `N_FIXED` credentials cached in Fixed,
    /// and up to `N_STANDARD` credentials cached in `Standard`.)
    pub fn build_cached_slice_book<
        'a,
        const N_FIXED: usize,
        const N_STANDARD: usize,
        P: CryptoProvider,
    >(
        fixed_creds: &'a [MatchableCredential<Fixed, M>],
        standard_creds: &'a [MatchableCredential<Standard, M>],
    ) -> CachedSliceCredentialBook<'a, M, N_FIXED, N_STANDARD> {
        let fixed_source = SliceCredentialSource::new(fixed_creds);
        let fixed_cache = init_cache_from_source::<Fixed, _, N_FIXED, P>(&fixed_source);
        let fixed_source = CachedCredentialSource::<_, _, N_FIXED>::new(fixed_source, fixed_cache);

        let standard_source = SliceCredentialSource::new(standard_creds);
        let standard_cache = init_cache_from_source::<Standard, _, N_STANDARD, P>(&standard_source);
        let standard_source =
            CachedCredentialSource::<_, _, N_STANDARD>::new(standard_source, standard_cache);

        CredentialBookFromSources::new(fixed_source, standard_source)
    }

    #[cfg(feature = "alloc")]
    /// Constructs a new credential-book which owns all of the given credentials,
    /// and maintains pre-calculated cryptographic information about them
    /// for speedy advertisement deserialization.
    pub fn build_precalculated_owned_book<P: CryptoProvider>(
        fixed_iter: impl IntoIterator<Item = MatchableCredential<Fixed, M>>,
        standard_iter: impl IntoIterator<Item = MatchableCredential<Standard, M>>,
    ) -> PrecalculatedOwnedCredentialBook<M> {
        let fixed_source = PrecalculatedOwnedCredentialSource::<Fixed, M>::new::<P>(fixed_iter);
        let standard_source =
            PrecalculatedOwnedCredentialSource::<Standard, M>::new::<P>(standard_iter);
        CredentialBookFromSources::new(fixed_source, standard_source)
    }

    #[cfg(feature = "alloc")]
    /// Constructs a new credential-book which owns all of the given credentials,
    /// and maintains pre-calculated cryptographic information about them
    /// for speedy advertisement deserialization.
    pub fn build_precalculated_owned_book_with_id<P: CryptoProvider>(
        fixed_iter: impl IntoIterator<Item = MatchableCredential<Fixed, M>>,
        standard_iter: impl IntoIterator<Item = MatchableCredential<Standard, M>>,
    ) -> PrecalculatedOwnedCredentialBookWithId<M>
    where
        M: MatchedCredential + Clone,
    {
        let fixed_source = PrecalculatedOwnedFixedCredentialSourceWithId::<M>::new::<P>(fixed_iter);
        let standard_source =
            PrecalculatedOwnedStandardCredentialSourceWithId::<M>::new::<P>(standard_iter);
        CredentialBookFromSources::new(fixed_source, standard_source)
    }
}

// Now, for the implementation details. External implementors still need
// to be able to reference these types (since the returned types from
// [`CredentialBookBuilder`]'s convenience methods are just type-aliases),
// and if they want, they can use them as building-blocks to construct
// their own [`CredentialBook`]s, but they're largely just scaffolding.

/// A structure bundling both Fixed and Standard credential-sources to define
/// a credential-book which owns both of these independent sources.
pub struct CredentialBookFromSources<S0, S1> {
    /// The source for Fixed credentials.
    fixed_source: S0,
    /// The source for Standard credentials.
    standard_source: S1,
}

impl<'a, S0, S1> CredentialBookFromSources<S0, S1>
where
    Self: 'a,
    S0: CredentialSource<'a, Fixed>,
    S1: CredentialSource<'a, Standard, Matched = <S0 as CredentialSource<'a, Fixed>>::Matched>,
    <S0 as CredentialSource<'a, Fixed>>::Crypto: FixedDiscoveryCryptoMaterial,
    <S1 as CredentialSource<'a, Standard>>::Crypto: DiscoveryCryptoMaterial,
{
    /// Constructs a new [`CredentialBook`] out of the two given
    /// credential-sources, one for v0 and one for v1. The match-data
    /// of both credential sources must be the same.
    pub fn new(fixed_source: S0, standard_source: S1) -> Self {
        Self { fixed_source, standard_source }
    }
}

impl<'a, S0, S1> CredentialBook<'a> for CredentialBookFromSources<S0, S1>
where
    Self: 'a,
    S0: CredentialSource<'a, Fixed>,
    S1: CredentialSource<'a, Standard, Matched = <S0 as CredentialSource<'a, Fixed>>::Matched>,
    <S0 as CredentialSource<'a, Fixed>>::Crypto: FixedDiscoveryCryptoMaterial,
    <S1 as CredentialSource<'a, Standard>>::Crypto: DiscoveryCryptoMaterial,
{
    type Matched = <S0 as CredentialSource<'a, Fixed>>::Matched;
    type FixedCrypto = <S0 as CredentialSource<'a, Fixed>>::Crypto;
    type StandardCrypto = <S1 as CredentialSource<'a, Standard>>::Crypto;
    type FixedIterator = <S0 as CredentialSource<'a, Fixed>>::Iterator;
    type StandardIterator = <S1 as CredentialSource<'a, Standard>>::Iterator;

    fn fixed_iter(&'a self) -> Self::FixedIterator {
        self.fixed_source.iter()
    }
    fn standard_iter(&'a self) -> Self::StandardIterator {
        self.standard_source.iter()
    }
}

/// Type-level function used internally
/// by [`CachedCredentialSource`] in order to uniformly
/// refer to the "precalculated" crypto-material variants
/// for each protocol version.
pub(crate) mod precalculated_for_version {
    use crate::credential::{
        fixed::{Fixed, FixedDiscoveryCredential, PrecalculatedFixedDiscoveryCryptoMaterial},
        standard::{DiscoveryCredential, PrecalculatedDiscoveryCryptoMaterial, Standard},
        DiscoveryMetadataCryptoMaterial, ProtocolVersion,
    };
    use crypto_provider::CryptoProvider;

    pub trait MappingTrait<V: ProtocolVersion> {
        type Output: DiscoveryMetadataCryptoMaterial<V>;
        /// Provides pre-calculated crypto-material for the given
        /// discovery credential.
        fn precalculate<C: CryptoProvider>(
            discovery_credential: &V::DiscoveryCredential,
        ) -> Self::Output;
    }

    pub enum Marker {}

    impl MappingTrait<Fixed> for Marker {
        type Output = PrecalculatedFixedDiscoveryCryptoMaterial;
        fn precalculate<C: CryptoProvider>(
            discovery_credential: &FixedDiscoveryCredential,
        ) -> PrecalculatedFixedDiscoveryCryptoMaterial {
            PrecalculatedFixedDiscoveryCryptoMaterial::new::<C>(discovery_credential)
        }
    }

    impl MappingTrait<Standard> for Marker {
        type Output = PrecalculatedDiscoveryCryptoMaterial;
        fn precalculate<C: CryptoProvider>(
            discovery_credential: &DiscoveryCredential,
        ) -> PrecalculatedDiscoveryCryptoMaterial {
            discovery_credential.to_precalculated::<C>()
        }
    }
}

type PrecalculatedCryptoForProtocolVersion<V> =
    <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<V>>::Output;

fn precalculate_crypto_material<V: ProtocolVersion, C: CryptoProvider>(
    discovery_credential: &V::DiscoveryCredential,
) -> PrecalculatedCryptoForProtocolVersion<V>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<V>>::precalculate::<
        C,
    >(discovery_credential)
}

/// Iterator type for [`CachedCredentialSource`].
pub struct CachedCredentialSourceIterator<'a, V, S, const N: usize>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
    V: ProtocolVersion + 'a,
    S: CredentialSource<'a, V> + 'a,
    S::Crypto: Borrow<V::DiscoveryCredential>,
{
    /// The current index of the (enumerated) elements that we're iterating over.
    /// Always counts up at every iteration, and may lie outside of the range
    /// of the `cache` slice for uncached elements.
    current_index: usize,
    /// The cache of pre-calculated crypto-materials from the original source.
    ///
    /// The [`self.source_iterator`]'s (up-to) first `N` elements
    /// must match (up-to) the first `N` elements in the cache,
    /// and they must both appear in the same order.
    cache: &'a [Option<PrecalculatedCryptoForProtocolVersion<V>>; N],
    /// The iterator over the credentials in the original source
    source_iterator: S::Iterator,
}

impl<'a, V, S, const N: usize> Iterator for CachedCredentialSourceIterator<'a, V, S, N>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
    V: ProtocolVersion + 'a,
    S: CredentialSource<'a, V> + 'a,
    S::Crypto: Borrow<V::DiscoveryCredential>,
{
    type Item = (PossiblyCachedDiscoveryCryptoMaterial<'a, V>, S::Matched);
    fn next(&mut self) -> Option<Self::Item> {
        // Regardless of what we're going to do with the crypto-materials, we still need
        // to advance the underlying iterator, and bail if it runs out.
        let (discovery_credential, match_data) = self.source_iterator.next()?;
        // Check whether/not we have cached crypto-material for the current index
        let crypto = match self.cache.get(self.current_index) {
            Some(precalculated_crypto_entry) => {
                let precalculated_crypto = precalculated_crypto_entry
                    .as_ref()
                    .expect("iterator still going, but cache is not full?");
                PossiblyCachedDiscoveryCryptoMaterial::from_precalculated(precalculated_crypto)
            }
            None => PossiblyCachedDiscoveryCryptoMaterial::from_discovery_credential(
                discovery_credential.borrow().clone(),
            ),
        };
        // Advance the index forward to point to the next item in the cache.
        self.current_index += 1;
        Some((crypto, match_data))
    }
}

/// A [`CredentialSource`] which augments the externally-provided [`CredentialSource`] with
/// a cache containing up to the specified number of pre-calculated credentials.
pub struct CachedCredentialSource<V: ProtocolVersion, S, const N: usize>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    wrapped: S,
    cache: [Option<PrecalculatedCryptoForProtocolVersion<V>>; N],
}

/// Helper function to construct a cache for a [`CachedCredentialSource`] from
/// a reference to some source of discovery-credentials.
///
/// This function needs to be kept separate from [`CachedCredentialSource#new`]
/// to get around otherwise-tricky lifetime issues around ephemerally-borrowing
/// from a moved object within the body of a function.
pub(crate) fn init_cache_from_source<'a, V: ProtocolVersion, S, const N: usize, P: CryptoProvider>(
    original: &'a S,
) -> [Option<PrecalculatedCryptoForProtocolVersion<V>>; N]
where
    S: CredentialSource<'a, V> + 'a,
    S::Crypto: Borrow<V::DiscoveryCredential>,
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    let mut cache = [0u8; N].map(|_| None);
    for (cache_entry, source_credential) in cache.iter_mut().zip(original.iter()) {
        let (discovery_credential, _) = source_credential;
        let precalculated_crypto_material =
            precalculate_crypto_material::<V, P>(discovery_credential.borrow());
        let _ = cache_entry.insert(precalculated_crypto_material);
    }
    cache
}

impl<'a, V: ProtocolVersion, S, const N: usize> CachedCredentialSource<V, S, N>
where
    S: CredentialSource<'a, V> + 'a,
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    /// Constructs a [`CachedCredentialSource`] from the given [`CredentialSource`]
    /// and the given (initial) cache contents, as constructed via the
    /// [`init_cache_from_source`] helper function.
    pub(crate) fn new(
        wrapped: S,
        cache: [Option<PrecalculatedCryptoForProtocolVersion<V>>; N],
    ) -> Self {
        Self { wrapped, cache }
    }
}

/// Internal implementation of [`PossiblyCachedDiscoveryCryptoMaterial`] to hide
/// what crypto-material variants we're actually storing in cached
/// credential-books.
pub(crate) enum PossiblyCachedDiscoveryCryptoMaterialKind<'a, V: ProtocolVersion>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    Discovery(V::DiscoveryCredential),
    Precalculated(&'a PrecalculatedCryptoForProtocolVersion<V>),
}

/// Crypto-materials that are potentially references to
/// already-cached precomputed variants, or raw discovery
/// credentials.
pub struct PossiblyCachedDiscoveryCryptoMaterial<'a, V: ProtocolVersion>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    pub(crate) wrapped: PossiblyCachedDiscoveryCryptoMaterialKind<'a, V>,
}

impl<'a, V: ProtocolVersion> PossiblyCachedDiscoveryCryptoMaterial<'a, V>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    fn from_discovery_credential(discovery_credential: V::DiscoveryCredential) -> Self {
        Self { wrapped: PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(discovery_credential) }
    }
    fn from_precalculated(precalculated: &'a PrecalculatedCryptoForProtocolVersion<V>) -> Self {
        Self { wrapped: PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(precalculated) }
    }
}

impl<V: ProtocolVersion> DiscoveryMetadataCryptoMaterial<V>
    for PossiblyCachedDiscoveryCryptoMaterial<'_, V>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => x.metadata_nonce::<C>(),
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => x.metadata_nonce::<C>(),
        }
    }
}

impl FixedDiscoveryCryptoMaterial for PossiblyCachedDiscoveryCryptoMaterial<'_, Fixed> {
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C> {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => x.ldt_adv_cipher::<C>(),
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => x.ldt_adv_cipher::<C>(),
        }
    }
}

impl DiscoveryCryptoMaterial for PossiblyCachedDiscoveryCryptoMaterial<'_, Standard> {
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => {
                x.mic_short_salt_identity_resolution_material::<C>()
            }
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => {
                x.mic_short_salt_identity_resolution_material::<C>()
            }
        }
    }

    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => {
                x.mic_extended_salt_identity_resolution_material::<C>()
            }
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => {
                x.mic_extended_salt_identity_resolution_material::<C>()
            }
        }
    }

    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => {
                x.mic_short_salt_verification_material::<C>()
            }
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => {
                x.mic_short_salt_verification_material::<C>()
            }
        }
    }

    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => {
                x.mic_extended_salt_verification_material::<C>()
            }
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => {
                x.mic_extended_salt_verification_material::<C>()
            }
        }
    }

    fn identity_hint(&self) -> IdentityHint {
        match &self.wrapped {
            PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(x) => x.identity_hint(),
            PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(x) => x.identity_hint(),
        }
    }
}

impl<'a, V: ProtocolVersion, S, const N: usize> CredentialSource<'a, V>
    for CachedCredentialSource<V, S, N>
where
    Self: 'a,
    S: CredentialSource<'a, V> + 'a,
    S::Crypto: Borrow<V::DiscoveryCredential>,
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
    PossiblyCachedDiscoveryCryptoMaterial<'a, V>: DiscoveryMetadataCryptoMaterial<V>,
{
    type Matched = <S as CredentialSource<'a, V>>::Matched;
    type Crypto = PossiblyCachedDiscoveryCryptoMaterial<'a, V>;
    type Iterator = CachedCredentialSourceIterator<'a, V, S, N>;

    fn iter(&'a self) -> Self::Iterator {
        CachedCredentialSourceIterator {
            current_index: 0,
            cache: &self.cache,
            source_iterator: self.wrapped.iter(),
        }
    }
}

/// A simple credentials source for environments which are,
/// for all practical purposes, not space-constrained, and hence
/// can store an arbitrary amount of pre-calculated crypto-materials.
///
/// Requires `alloc` as a result of internally leveraging a `Vec`.
#[cfg(any(feature = "alloc", test))]
pub struct PrecalculatedOwnedCredentialSource<V: ProtocolVersion, M: MatchedCredential>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    credentials: Vec<(PrecalculatedCryptoForProtocolVersion<V>, M)>,
}

#[cfg(any(feature = "alloc", test))]
impl<V: ProtocolVersion, M: MatchedCredential> PrecalculatedOwnedCredentialSource<V, M>
where
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
{
    /// Pre-calculates crypto material for the given credentials, and constructs a
    /// credentials source which holds owned copies of this crypto-material.
    pub fn new<P: CryptoProvider>(
        credential_iter: impl IntoIterator<Item = MatchableCredential<V, M>>,
    ) -> Self {
        let credentials = credential_iter
            .into_iter()
            .map(|credential| {
                (
                    precalculate_crypto_material::<V, P>(&credential.discovery_credential),
                    credential.match_data,
                )
            })
            .collect();
        Self { credentials }
    }
}

#[cfg(any(feature = "alloc", test))]
fn reference_crypto_and_match_data<C, M: MatchedCredential>(
    pair_ref: &(C, M),
) -> (&C, ReferencedMatchedCredential<'_, M>) {
    let (c, m) = pair_ref;
    (c, m.into())
}

#[cfg(any(feature = "alloc", test))]
impl<'a, V: ProtocolVersion, M: MatchedCredential> CredentialSource<'a, V>
    for PrecalculatedOwnedCredentialSource<V, M>
where
    Self: 'a,
    precalculated_for_version::Marker: precalculated_for_version::MappingTrait<V>,
    &'a PrecalculatedCryptoForProtocolVersion<V>: DiscoveryMetadataCryptoMaterial<V>,
{
    type Matched = ReferencedMatchedCredential<'a, M>;
    type Crypto = &'a PrecalculatedCryptoForProtocolVersion<V>;
    type Iterator = core::iter::Map<
        core::slice::Iter<'a, (PrecalculatedCryptoForProtocolVersion<V>, M)>,
        fn(
            &'a (PrecalculatedCryptoForProtocolVersion<V>, M),
        )
            -> (&'a PrecalculatedCryptoForProtocolVersion<V>, ReferencedMatchedCredential<'a, M>),
    >;

    fn iter(&'a self) -> Self::Iterator {
        self.credentials.iter().map(reference_crypto_and_match_data)
    }
}

/// Type-alias for credential sources which are provided via slice credential-sources
/// with a pre-calculated credential cache layered on top.
pub type CachedSliceCredentialSource<'a, V, M, const N: usize> =
    CachedCredentialSource<V, SliceCredentialSource<'a, V, M>, N>;

/// A [`CredentialBook`] whose sources for Fixed and Standard credentials come from the given slices
/// of discovery credentials, with crypto-materials for up to the given number of credentials
/// from the beginning of each slice kept in an in-memory cache.
pub type CachedSliceCredentialBook<'a, M, const N_FIXED: usize, const N_STANDARD: usize> =
    CredentialBookFromSources<
        CachedSliceCredentialSource<'a, Fixed, M, N_FIXED>,
        CachedSliceCredentialSource<'a, Standard, M, N_STANDARD>,
    >;

#[cfg(any(feature = "alloc", test))]
/// A credential-book which owns all of its (non-matched) credential data,
/// and maintains pre-calculated cryptographic information about all
/// stored credentials for speedy advertisement deserialization.
///
/// Use this credential book if memory usage is not terribly tight,
/// and you're operating in an environment with an allocator.
pub type PrecalculatedOwnedCredentialBook<M> = CredentialBookFromSources<
    PrecalculatedOwnedCredentialSource<Fixed, M>,
    PrecalculatedOwnedCredentialSource<Standard, M>,
>;

#[cfg(any(feature = "alloc", test))]
/// A credential-book which owns all of its (non-matched) credential data,
/// and maintains pre-calculated cryptographic information about all
/// stored credentials for speedy advertisement deserialization.
pub type PrecalculatedOwnedCredentialBookWithId<M> = CredentialBookFromSources<
    PrecalculatedOwnedFixedCredentialSourceWithId<M>,
    PrecalculatedOwnedStandardCredentialSourceWithId<M>,
>;

#[cfg(any(feature = "alloc", test))]
/// A simple credentials source that holds owned, pre-calculated Fixed crypto-materials.
pub struct PrecalculatedOwnedFixedCredentialSourceWithId<M: MatchedCredential> {
    credentials:
        Vec<
            (
                <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                    Fixed,
                >>::Output,
                M,
            ),
        >,
}

#[cfg(any(feature = "alloc", test))]
impl<M: MatchedCredential + Clone> PrecalculatedOwnedFixedCredentialSourceWithId<M> {
    /// Pre-calculates crypto material for the given credentials and constructs a
    /// new source which owns this crypto-material.
    pub fn new<P: CryptoProvider>(
        credential_iter: impl IntoIterator<Item = MatchableCredential<Fixed, M>>,
    ) -> Self {
        let credentials = credential_iter
            .into_iter()
            .map(|credential| {
                (
                    <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                        Fixed,
                    >>::precalculate::<P>(&credential.discovery_credential),
                    credential.match_data,
                )
            })
            .collect();
        Self { credentials }
    }
}

#[cfg(any(feature = "alloc", test))]
/// A simple credentials source that holds owned, pre-calculated Standard crypto-materials.
pub struct PrecalculatedOwnedStandardCredentialSourceWithId<M: MatchedCredential> {
    credentials:
        Vec<(
            <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                Standard,
            >>::Output,
            M,
        )>,
}

#[cfg(any(feature = "alloc", test))]
impl<M: MatchedCredential + Clone> PrecalculatedOwnedStandardCredentialSourceWithId<M> {
    /// Pre-calculates crypto material for the given credentials and constructs a
    /// new source which owns this crypto-material.
    pub fn new<P: CryptoProvider>(
        credential_iter: impl IntoIterator<Item = MatchableCredential<Standard, M>>,
    ) -> Self {
        let credentials = credential_iter
            .into_iter()
            .map(|credential| {
                (
                    <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                        Standard,
                    >>::precalculate::<P>(&credential.discovery_credential),
                    credential.match_data,
                )
            })
            .collect();
        Self { credentials }
    }
}

#[cfg(any(feature = "alloc", test))]
/// Mapping function for the iterator to return a reference to the crypto material
/// and a clone of the match data.
fn crypto_and_cloned_match_data<C, M: MatchedCredential + Clone>(pair_ref: &(C, M)) -> (&C, M) {
    let (c, m) = pair_ref;
    (c, m.clone())
}

#[cfg(any(feature = "alloc", test))]
impl<'a, M: MatchedCredential + Clone> CredentialSource<'a, Fixed>
    for PrecalculatedOwnedFixedCredentialSourceWithId<M>
where
    Self: 'a,
{
    type Matched = M;
    type Crypto = &'a <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
        Fixed,
    >>::Output;
    type Iterator = core::iter::Map<
        core::slice::Iter<
            'a,
            (
                <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                    Fixed,
                >>::Output,
                M,
            ),
        >,
        fn(
            &'a (
                <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                    Fixed,
                >>::Output,
                M,
            ),
        ) -> (
            &'a <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                Fixed,
            >>::Output,
            M,
        ),
    >;

    fn iter(&'a self) -> Self::Iterator {
        self.credentials.iter().map(crypto_and_cloned_match_data)
    }
}

#[cfg(any(feature = "alloc", test))]
impl<'a, M: MatchedCredential + Clone> CredentialSource<'a, Standard>
    for PrecalculatedOwnedStandardCredentialSourceWithId<M>
where
    Self: 'a,
{
    type Matched = M;
    type Crypto =
        &'a <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
            Standard,
        >>::Output;
    type Iterator = core::iter::Map<
        core::slice::Iter<
            'a,
            (
                <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                    Standard,
                >>::Output,
                M,
            ),
        >,
        fn(
            &'a (
                <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                    Standard,
                >>::Output,
                M,
            ),
        ) -> (
            &'a <precalculated_for_version::Marker as precalculated_for_version::MappingTrait<
                Standard,
            >>::Output,
            M,
        ),
    >;

    fn iter(&'a self) -> Self::Iterator {
        self.credentials.iter().map(crypto_and_cloned_match_data)
    }
}

/// Enum to unify crypto materials from three different sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]

pub enum ChainedCrypto<A, B, C> {
    /// Crypto material from the high priority source.
    HighPriority(A),
    /// Crypto material from the medium priority source.
    MediumPriority(B),
    /// Crypto material from the low priority source.
    LazyLoaded(C),
}

impl<V, A, B, C> DiscoveryMetadataCryptoMaterial<V> for ChainedCrypto<A, B, C>
where
    V: ProtocolVersion,
    A: DiscoveryMetadataCryptoMaterial<V>,
    B: DiscoveryMetadataCryptoMaterial<V>,
    C: DiscoveryMetadataCryptoMaterial<V>,
{
    fn metadata_nonce<Cr: CryptoProvider>(&self) -> [u8; 12] {
        match self {
            ChainedCrypto::HighPriority(a) => a.metadata_nonce::<Cr>(),
            ChainedCrypto::MediumPriority(b) => b.metadata_nonce::<Cr>(),
            ChainedCrypto::LazyLoaded(c) => c.metadata_nonce::<Cr>(),
        }
    }
}

impl<A, B, C> FixedDiscoveryCryptoMaterial for ChainedCrypto<A, B, C>
where
    A: FixedDiscoveryCryptoMaterial,
    B: FixedDiscoveryCryptoMaterial,
    C: FixedDiscoveryCryptoMaterial,
{
    fn ldt_adv_cipher<Cr: CryptoProvider>(
        &self,
    ) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<Cr> {
        match self {
            ChainedCrypto::HighPriority(a) => a.ldt_adv_cipher::<Cr>(),
            ChainedCrypto::MediumPriority(b) => b.ldt_adv_cipher::<Cr>(),
            ChainedCrypto::LazyLoaded(c) => c.ldt_adv_cipher::<Cr>(),
        }
    }
}

impl<A, B, C> DiscoveryCryptoMaterial for ChainedCrypto<A, B, C>
where
    A: DiscoveryCryptoMaterial,
    B: DiscoveryCryptoMaterial,
    C: DiscoveryCryptoMaterial,
{
    fn mic_short_salt_identity_resolution_material<Cr: CryptoProvider>(
        &self,
    ) -> crate::credential::standard::MicShortSaltSectionIdentityResolutionMaterial {
        match self {
            ChainedCrypto::HighPriority(a) => a.mic_short_salt_identity_resolution_material::<Cr>(),
            ChainedCrypto::MediumPriority(b) => {
                b.mic_short_salt_identity_resolution_material::<Cr>()
            }
            ChainedCrypto::LazyLoaded(c) => c.mic_short_salt_identity_resolution_material::<Cr>(),
        }
    }

    fn mic_extended_salt_identity_resolution_material<Cr: CryptoProvider>(
        &self,
    ) -> crate::credential::standard::MicExtendedSaltSectionIdentityResolutionMaterial {
        match self {
            ChainedCrypto::HighPriority(a) => {
                a.mic_extended_salt_identity_resolution_material::<Cr>()
            }
            ChainedCrypto::MediumPriority(b) => {
                b.mic_extended_salt_identity_resolution_material::<Cr>()
            }
            ChainedCrypto::LazyLoaded(c) => {
                c.mic_extended_salt_identity_resolution_material::<Cr>()
            }
        }
    }

    fn mic_short_salt_verification_material<Cr: CryptoProvider>(
        &self,
    ) -> crate::credential::standard::MicShortSaltSectionVerificationMaterial {
        match self {
            ChainedCrypto::HighPriority(a) => a.mic_short_salt_verification_material::<Cr>(),
            ChainedCrypto::MediumPriority(b) => b.mic_short_salt_verification_material::<Cr>(),
            ChainedCrypto::LazyLoaded(c) => c.mic_short_salt_verification_material::<Cr>(),
        }
    }

    fn mic_extended_salt_verification_material<Cr: CryptoProvider>(
        &self,
    ) -> crate::credential::standard::MicExtendedSaltSectionVerificationMaterial {
        match self {
            ChainedCrypto::HighPriority(a) => a.mic_extended_salt_verification_material::<Cr>(),
            ChainedCrypto::MediumPriority(b) => b.mic_extended_salt_verification_material::<Cr>(),
            ChainedCrypto::LazyLoaded(c) => c.mic_extended_salt_verification_material::<Cr>(),
        }
    }

    fn identity_hint(&self) -> IdentityHint {
        match self {
            ChainedCrypto::HighPriority(a) => a.identity_hint(),
            ChainedCrypto::MediumPriority(b) => b.identity_hint(),
            ChainedCrypto::LazyLoaded(c) => c.identity_hint(),
        }
    }
}

/// A credential book that chains three other credential books.
///
/// This is useful for combining:
/// 1. A small, high priority, immutable set of private group credentials.
/// 2. A medium priority, frequently-used set of contact group credentials (LRU cache).
/// 3. A much larger, low priority, infrequently-used set of contact group credentials (on-demand / lazy loaded).
///
/// The `Matched` type of all books must be the same.
pub struct ChainedCredentialBook<A, B, C> {
    // This is a high priority credential book.
    // It will be checked first.
    high_priority: A,
    // This is a medium priority credential book.
    // It will be checked second.
    medium_priority: B,
    // This is a on-demand lazy loaded credential book.
    // It will only be populated when the previous two books fail to decrypt the advertisement.
    lazy_loaded: C,
}

impl<A, B, C> ChainedCredentialBook<A, B, C> {
    /// Creates a new linked credential book.
    pub fn new(high_priority: A, medium_priority: B, lazy_loaded: C) -> Self {
        Self { high_priority, medium_priority, lazy_loaded }
    }
}

/// Iterator for `ChainedCredentialBook`.
/// Iterator component for `ChainedCredentialBook`.
///
/// Maps an iterator of `(DiscoveryCrypto, MatchData)` to `(ChainedCrypto, MatchData)`
/// using a function pointer to allow naming the type.
type MappedIter<I, SrcCrypto, MatchData, DestCrypto> =
    Map<I, fn((SrcCrypto, MatchData)) -> (DestCrypto, MatchData)>;

/// Type alias to simplify `Chain<Chain<A, B>, C>`.
type ChainedIter<A, B, C> = Chain<Chain<A, B>, C>;

#[allow(trivial_casts)]
impl<'a, A, B, C> CredentialBook<'a> for ChainedCredentialBook<A, B, C>
where
    A: CredentialBook<'a>,
    B: CredentialBook<'a, Matched = A::Matched>,
    C: CredentialBook<'a, Matched = A::Matched>,
{
    type Matched = A::Matched;
    type FixedCrypto = ChainedCrypto<A::FixedCrypto, B::FixedCrypto, C::FixedCrypto>;
    type StandardCrypto = ChainedCrypto<A::StandardCrypto, B::StandardCrypto, C::StandardCrypto>;

    type FixedIterator = ChainedIter<
        MappedIter<A::FixedIterator, A::FixedCrypto, Self::Matched, Self::FixedCrypto>,
        MappedIter<B::FixedIterator, B::FixedCrypto, Self::Matched, Self::FixedCrypto>,
        MappedIter<C::FixedIterator, C::FixedCrypto, Self::Matched, Self::FixedCrypto>,
    >;

    type StandardIterator = ChainedIter<
        MappedIter<A::StandardIterator, A::StandardCrypto, Self::Matched, Self::StandardCrypto>,
        MappedIter<B::StandardIterator, B::StandardCrypto, Self::Matched, Self::StandardCrypto>,
        MappedIter<C::StandardIterator, C::StandardCrypto, Self::Matched, Self::StandardCrypto>,
    >;

    fn fixed_iter(&'a self) -> Self::FixedIterator {
        chain!(
            self.high_priority
                .fixed_iter()
                .map((|(c, m)| (ChainedCrypto::HighPriority(c), m)) as fn(_) -> _),
            self.medium_priority
                .fixed_iter()
                .map((|(c, m)| (ChainedCrypto::MediumPriority(c), m)) as fn(_) -> _),
            self.lazy_loaded
                .fixed_iter()
                .map((|(c, m)| (ChainedCrypto::LazyLoaded(c), m)) as fn(_) -> _)
        )
    }

    fn standard_iter(&'a self) -> Self::StandardIterator {
        chain!(
            self.high_priority
                .standard_iter()
                .map((|(c, m)| (ChainedCrypto::HighPriority(c), m)) as fn(_) -> _),
            self.medium_priority
                .standard_iter()
                .map((|(c, m)| (ChainedCrypto::MediumPriority(c), m)) as fn(_) -> _),
            self.lazy_loaded
                .standard_iter()
                .map((|(c, m)| (ChainedCrypto::LazyLoaded(c), m)) as fn(_) -> _)
        )
    }
}
