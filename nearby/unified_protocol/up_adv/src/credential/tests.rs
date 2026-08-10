// Copyright 2023 Google LLC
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

//! Tests of functionality related to credentials, credential-views, and credential suppliers.

extern crate alloc;

use crate::credential::book::{
    init_cache_from_source, CachedCredentialSource, ChainedCredentialBook, CredentialBook,
    CredentialBookBuilder, PossiblyCachedDiscoveryCryptoMaterialKind,
};
use crate::credential::fixed::{Fixed, FixedDiscoveryCredential};
use crate::credential::matched::{
    EmptyMatchedCredential, KeySeedMatchedCredential, MatchedCredentialWithId,
    ReferencedMatchedCredential,
};
use crate::credential::source::{CredentialSource, SliceCredentialSource};
use crate::credential::standard::MicSectionVerificationMaterial;
use crate::credential::standard::{
    BroadcastCredential, DiscoveryCredential, DiscoveryCryptoMaterial, Standard,
};
use crate::credential::MatchableCredential;
use crate::credential::MatchedCredential;
use crate::v0::{identity_hint::IdentityHint, IdentityToken, IDENTITY_TOKEN_LEN};
use alloc::vec;
use alloc::vec::Vec;
use crypto_provider_default::CryptoProviderImpl;

fn get_zeroed_v0_discovery_credential() -> FixedDiscoveryCredential {
    FixedDiscoveryCredential::new([0u8; 32], [0u8; 32])
}

fn get_constant_packed_v1_discovery_credential(value: u8) -> DiscoveryCredential {
    BroadcastCredential::new(
        [value; 32],
        IdentityToken::from([value; IDENTITY_TOKEN_LEN]),
        IdentityHint::from_byte(0x00),
    )
    .derive_discovery_credential::<CryptoProviderImpl>()
}

#[test]
fn cached_credential_source_keeps_same_entries_as_original() {
    let creds: [MatchableCredential<Standard, KeySeedMatchedCredential>; 5] = [0u8, 1, 2, 3, 4]
        .map(|x| {
            let match_data = KeySeedMatchedCredential::from([x; 32]);
            MatchableCredential {
                discovery_credential: get_constant_packed_v1_discovery_credential(x),
                match_data,
            }
        });
    let supplier = SliceCredentialSource::new(&creds);
    let cache = init_cache_from_source::<_, _, 3, CryptoProviderImpl>(&supplier);
    let cached = CachedCredentialSource::new(supplier, cache);
    let cached_view = &cached;
    assert_eq!(cached_view.iter().count(), 5);
    // Now we're going to check that the pairings between the match-data
    // and the MIC hmac key wind up being the same between the original
    // creds list and what's provided by the cached source.
    let expected: Vec<_> = creds
        .iter()
        .map(|cred| {
            (
                *cred
                    .discovery_credential
                    .mic_extended_salt_verification_material::<CryptoProviderImpl>()
                    .mic_hmac_key()
                    .as_bytes(),
                ReferencedMatchedCredential::from(&cred.match_data),
            )
        })
        .collect();
    let actual: Vec<_> = cached_view
        .iter()
        .map(|(crypto_material, match_data)| {
            (
                *crypto_material
                    .mic_extended_salt_verification_material::<CryptoProviderImpl>()
                    .mic_hmac_key()
                    .as_bytes(),
                match_data,
            )
        })
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn cached_credential_source_has_requested_cache_size() {
    let creds: [MatchableCredential<Fixed, EmptyMatchedCredential>; 10] =
        [0u8; 10].map(|_| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: EmptyMatchedCredential,
        });
    let supplier = SliceCredentialSource::new(&creds);
    let cache = init_cache_from_source::<_, _, 5, CryptoProviderImpl>(&supplier);
    let cached = CachedCredentialSource::new(supplier, cache);
    let cached_view = &cached;
    assert_eq!(cached_view.iter().count(), 10);
    for (i, (cred, _)) in cached_view.iter().enumerate() {
        if i < 5 {
            // Should be cached
            if let PossiblyCachedDiscoveryCryptoMaterialKind::Precalculated(_) = cred.wrapped {
            } else {
                panic!("Credential #{} was not cached", i);
            }
        } else {
            // Should be discovery credentials
            if let PossiblyCachedDiscoveryCryptoMaterialKind::Discovery(_) = cred.wrapped {
            } else {
                panic!("Credential #{} was not supposed to be cached", i);
            }
        }
    }
}

#[test]
fn precalculated_owned_book_with_id_iterates_correctly() {
    let fixed_creds: [MatchableCredential<Fixed, MatchedCredentialWithId<Vec<u8>>>; 2] = [0, 1]
        .map(|i| {
            let match_data = MatchedCredentialWithId::new(vec![i], i as i64);
            MatchableCredential {
                discovery_credential: get_zeroed_v0_discovery_credential(),
                match_data,
            }
        });
    let standard_creds: [MatchableCredential<Standard, MatchedCredentialWithId<Vec<u8>>>; 3] =
        [2, 3, 4].map(|i| {
            let match_data = MatchedCredentialWithId::new(vec![i], i as i64);
            MatchableCredential {
                discovery_credential: get_constant_packed_v1_discovery_credential(i),
                match_data,
            }
        });

    let v0_expected: Vec<_> = fixed_creds
        .iter()
        .map(|c| (c.match_data.id(), c.match_data.fetch_encrypted_metadata().unwrap()))
        .collect();

    let v1_expected: Vec<_> = standard_creds
        .iter()
        .map(|c| (c.match_data.id(), c.match_data.fetch_encrypted_metadata().unwrap()))
        .collect();

    let book = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        fixed_creds,
        standard_creds,
    );

    let v0_from_book: Vec<_> =
        book.fixed_iter().map(|(_, m)| (m.id(), m.fetch_encrypted_metadata().unwrap())).collect();

    assert_eq!(v0_from_book, v0_expected);

    let v1_from_book: Vec<_> = book
        .standard_iter()
        .map(|(_, m)| (m.id(), m.fetch_encrypted_metadata().unwrap()))
        .collect();

    assert_eq!(v1_from_book, v1_expected);
}

mod coverage_gaming {
    use crate::credential::MetadataDecryptionError;
    use alloc::format;

    #[test]
    fn metadata_decryption_error_debug() {
        let err = MetadataDecryptionError;
        let _ = format!("{err:?}");
    }
}

#[test]
fn v1_credential_hint() {
    use rand::{rngs::StdRng, Rng, SeedableRng};

    let mut rng = StdRng::seed_from_u64(0xDEADBEEF);
    let key_seed = rng.gen();
    let identity_token = IdentityToken::from(rng.gen::<[u8; 16]>());
    let identity_hint = IdentityHint::from_byte(0xAB);

    let cred = BroadcastCredential::new(key_seed, identity_token, identity_hint);
    let discovery_cred = cred.derive_discovery_credential::<CryptoProviderImpl>();

    assert_eq!(cred.identity_hint, identity_hint);
    assert_eq!(discovery_cred.identity_hint, identity_hint);
}

#[test]
fn chained_book_iterates_all_three_sources_v0() {
    let creds_a: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [1, 2].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_a = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_a,
        [],
    );

    let creds_b: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [3, 4].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_b = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_b,
        [],
    );

    let creds_c: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [5, 6].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_c = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_c,
        [],
    );

    let chained = ChainedCredentialBook::new(&book_a, &book_b, &book_c);

    let ids: Vec<i64> = chained.fixed_iter().map(|(_, m)| m.id()).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn chained_book_iterates_all_three_sources_v1() {
    let creds_a: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [1, 2].map(|i| MatchableCredential {
            discovery_credential: get_constant_packed_v1_discovery_credential(i),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_a = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        [],
        creds_a,
    );

    let creds_b: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [3, 4].map(|i| MatchableCredential {
            discovery_credential: get_constant_packed_v1_discovery_credential(i),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_b = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        [],
        creds_b,
    );

    let creds_c: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [5, 6].map(|i| MatchableCredential {
            discovery_credential: get_constant_packed_v1_discovery_credential(i),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_c = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        [],
        creds_c,
    );

    let chained = ChainedCredentialBook::new(&book_a, &book_b, &book_c);

    let ids: Vec<i64> = chained.standard_iter().map(|(_, m)| m.id()).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn chained_book_handles_empty_first() {
    let book_a =
        CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>([], []);

    let creds_b: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [3, 4].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_b = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_b,
        [],
    );

    let creds_c: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [5, 6].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_c = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_c,
        [],
    );

    let chained = ChainedCredentialBook::new(&book_a, &book_b, &book_c);

    let ids: Vec<i64> = chained.fixed_iter().map(|(_, m)| m.id()).collect();
    assert_eq!(ids, vec![3, 4, 5, 6]);
}

#[test]
fn chained_book_handles_empty_second() {
    let creds_a: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [1, 2].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_a = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_a,
        [],
    );

    let book_b =
        CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>([], []);

    let creds_c: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [5, 6].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_c = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_c,
        [],
    );

    let chained = ChainedCredentialBook::new(&book_a, &book_b, &book_c);

    let ids: Vec<i64> = chained.fixed_iter().map(|(_, m)| m.id()).collect();
    assert_eq!(ids, vec![1, 2, 5, 6]);
}

#[test]
fn chained_book_handles_empty_third() {
    let creds_a: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [1, 2].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_a = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_a,
        [],
    );

    let creds_b: [MatchableCredential<_, MatchedCredentialWithId<Vec<u8>>>; 2] =
        [3, 4].map(|i| MatchableCredential {
            discovery_credential: get_zeroed_v0_discovery_credential(),
            match_data: MatchedCredentialWithId::new(vec![i], i as i64),
        });
    let book_b = CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>(
        creds_b,
        [],
    );

    let book_c =
        CredentialBookBuilder::build_precalculated_owned_book_with_id::<CryptoProviderImpl>([], []);

    let chained = ChainedCredentialBook::new(&book_a, &book_b, &book_c);

    let ids: Vec<i64> = chained.fixed_iter().map(|(_, m)| m.id()).collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
}
