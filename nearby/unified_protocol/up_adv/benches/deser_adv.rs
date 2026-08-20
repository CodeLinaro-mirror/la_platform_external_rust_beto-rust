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

#![allow(
    missing_docs,
    unused_results,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use criterion::{black_box, criterion_group, criterion_main, Bencher, Criterion};
use crypto_provider::{CryptoProvider, CryptoRng};
use crypto_provider_default::CryptoProviderImpl;
use ldt_np_adv::{V0IdentityToken, V0Salt, V0_IDENTITY_TOKEN_LEN};

use np_hkdf::{DerivedSectionKeys, NpKeySeedHkdf};
use rand::{Rng as _, SeedableRng as _};
use strum::IntoEnumIterator;
use up_adv::buffer::{AdvBuffer, StackBuffer};
use up_adv::credential::matched::EmptyMatchedCredential;
use up_adv::deserialization_arena;
use up_adv::legacy::serialize::UnencryptedEncoder;
use up_adv::v0::IdentityToken;
use up_adv::{
    credential::{book::*, v0::*, v1::*, *},
    deserialize_advertisement,
    legacy::{
        data_elements::actions::{ActionBits, ActionsDataElement},
        serialize::{AdvBuilder as LegacyAdvBuilder, LdtEncoder},
    },
    shared_data::TxPower,
    v0::{
        data_elements::{GenericDataElement, TxPowerDataElement},
        deserialize::VerificationMode,
        serialize::{
            AdvBuilder as ExtendedAdvBuilder, MicEncryptedSectionEncoder, SectionBuilder,
            SectionEncoder, UnencryptedSectionEncoder,
        },
    },
};

const TEST_BUFFER_SIZE: usize = 250;

pub fn deser_adv_v1_encrypted(c: &mut Criterion) {
    let mut crypto_rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();

    for crypto_type in CryptoMaterialType::iter() {
        for &identity_type in &[VerificationMode::Mic] {
            for &num_identities in &[10, 100, 1000] {
                for &num_sections in &[1, 2] {
                    // measure worst-case performance -- the correct identities will be the last
                    // num_sections of the identities to be tried
                    c.bench_function(
                        &format!(
                            "Deser Standard encrypted: crypto={crypto_type:?}/mode={identity_type:?}/ids={num_identities}/sections={num_sections}"
                        ),
                        |b| {
                            let identities = (0..num_identities)
                                .map(|_| V1Identity::random::<CryptoProviderImpl>(&mut crypto_rng))
                                .collect::<Vec<_>>();

                            let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                            let mut adv_builder = ExtendedAdvBuilder::new_unsalted(buffer);

                            // take the first n identities, one section per identity
                            for identity in identities.iter().take(num_sections) {
                                let broadcast_cm = BroadcastCredential::new(
                                    identity.key_seed,
                                    identity.identity_token,
                                );
                                match identity_type {
                                    VerificationMode::Mic => {
                                        let mut sb = adv_builder
                                            .section_builder(MicEncryptedSectionEncoder::<_>::new_random_salt::<CryptoProviderImpl>(
                                                &mut crypto_rng,
                                                &broadcast_cm,
                                            ))
                                            .unwrap();

                                        add_des(&mut sb);
                                        sb.add_to_advertisement::<CryptoProviderImpl>();
                                    }
                                }
                            }

                            let adv = adv_builder.into_advertisement();

                            run_with_v1_creds::<
                                CryptoProviderImpl
                            >(
                                b, crypto_type, identities, adv.as_slice(),
                            )
                        },
                    );
                }
            }
        }
    }
}

pub fn deser_adv_v1_plaintext(c: &mut Criterion) {
    c.bench_function("Deser Standard plaintext: sections=1", |b| {
        let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
        let mut adv_builder = ExtendedAdvBuilder::new_unsalted(buffer);

        let mut sb = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();

        add_des(&mut sb);
        sb.add_to_advertisement::<CryptoProviderImpl>();

        let adv = adv_builder.into_advertisement();

        run_with_v1_creds::<CryptoProviderImpl>(
            b,
            CryptoMaterialType::MinFootprint,
            vec![],
            adv.as_slice(),
        )
    });
}

pub fn deser_adv_v0_encrypted(c: &mut Criterion) {
    let mut rng = rand::rngs::StdRng::from_entropy();
    for crypto_type in CryptoMaterialType::iter() {
        for &num_identities in &[10, 100, 1000] {
            // measure worst-case performance -- the correct identities will be the last
            // num_sections of the identities to be tried
            c.bench_function(
                &format!("Deser Fixed encrypted: crypto={crypto_type:?}/ids={num_identities}"),
                |b| {
                    let identities = (0..num_identities)
                        .map(|_| V0Identity::random(&mut rng))
                        .collect::<Vec<_>>();

                    let identity = &identities[0];

                    let broadcast_cm =
                        FixedBroadcastCredential::new(identity.key_seed, identity.identity_token);

                    let mut adv_builder = LegacyAdvBuilder::new_unsalted(LdtEncoder::<
                        CryptoProviderImpl,
                    >::new_unsalted(
                        V0Salt::from(rng.gen::<[u8; 2]>()),
                        &broadcast_cm,
                    ));

                    let action_bits = ActionBits::default();
                    adv_builder.add_data_element(ActionsDataElement::from(action_bits)).unwrap();

                    let adv = adv_builder.into_advertisement().unwrap();

                    run_with_v0_creds::<CryptoProviderImpl>(
                        b,
                        crypto_type,
                        identities,
                        adv.as_slice(),
                    )
                },
            );
        }
    }
}

pub fn deser_adv_v0_plaintext(c: &mut Criterion) {
    let mut adv_builder = LegacyAdvBuilder::new_unsalted(UnencryptedEncoder);

    let action_bits = ActionBits::default();
    adv_builder.add_data_element(ActionsDataElement::from(action_bits)).unwrap();
    let adv = adv_builder.into_advertisement().unwrap();

    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);

    for &num_advs in &[1, 10, 100, 1000] {
        c.bench_function(
            format!("Deser Fixed plaintext with {num_advs} advertisements").as_str(),
            |b| {
                b.iter(|| {
                    for _ in 0..num_advs {
                        let mut buffer =
                            StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                        let arena = deserialization_arena!(&mut buffer);
                        black_box(
                            deserialize_advertisement::<_, _, CryptoProviderImpl>(
                                arena,
                                black_box(adv.as_slice()),
                                black_box(&cred_book),
                            )
                            .expect("Should succeed"),
                        );
                    }
                })
            },
        );
    }
}

/// Benchmark decrypting a Fixed advertisement with credentials built from the reversed list of
/// identities
fn run_with_v0_creds<C>(
    b: &mut Bencher,
    crypto_material_type: CryptoMaterialType,
    identities: Vec<V0Identity>,
    adv: &[u8],
) where
    C: CryptoProvider,
{
    let mut creds = identities
        .into_iter()
        .map(|identity| identity.into_discovery_credential::<C>())
        .map(|crypto_material| MatchableCredential {
            discovery_credential: crypto_material,
            match_data: EmptyMatchedCredential,
        })
        .collect::<Vec<_>>();

    // reverse the identities so that we're scanning to the end of the
    // cred source for predictably bad performance
    creds.reverse();

    match crypto_material_type {
        CryptoMaterialType::MinFootprint => {
            // Cache size of 0 => only min-footprint creds
            let cred_book = CredentialBookBuilder::<_>::build_cached_slice_book::<
                0,
                0,
                CryptoProviderImpl,
            >(&creds, &[]);

            b.iter(|| {
                let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                let arena = deserialization_arena!(&mut buffer);
                black_box(
                    deserialize_advertisement::<_, _, C>(arena, adv, &cred_book)
                        .map(|_| 0_u8)
                        .unwrap(),
                )
            });
        }
        CryptoMaterialType::Precalculated => {
            let cred_book = CredentialBookBuilder::<_>::build_precalculated_owned_book::<C>(
                creds,
                core::iter::empty(),
            );
            b.iter(|| {
                let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                let arena = deserialization_arena!(&mut buffer);
                black_box(
                    deserialize_advertisement::<_, _, C>(arena, adv, &cred_book)
                        .map(|_| 0_u8)
                        .unwrap(),
                )
            });
        }
    }
}

/// Benchmark decrypting a Standard advertisement with credentials built from the reversed list of
/// identities
fn run_with_v1_creds<C>(
    b: &mut Bencher,
    crypto_material_type: CryptoMaterialType,
    identities: Vec<V1Identity>,
    adv: &[u8],
) where
    C: CryptoProvider,
{
    let mut creds = identities
        .into_iter()
        .map(|identity| identity.into_discovery_credential::<C>())
        .map(|crypto_material| MatchableCredential {
            discovery_credential: crypto_material,
            match_data: EmptyMatchedCredential,
        })
        .collect::<Vec<_>>();

    // reverse the identities so that we're scanning to the end of the
    // cred source for predictably bad performance
    creds.reverse();

    match crypto_material_type {
        CryptoMaterialType::MinFootprint => {
            // Cache size of 0 => only min-footprint creds
            let cred_book = CredentialBookBuilder::<_>::build_cached_slice_book::<
                0,
                0,
                CryptoProviderImpl,
            >(&[], &creds);

            b.iter(|| {
                let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                let arena = deserialization_arena!(&mut buffer);
                black_box(
                    deserialize_advertisement::<_, _, C>(arena, adv, &cred_book)
                        .map(|_| 0_u8)
                        .unwrap(),
                )
            });
        }
        CryptoMaterialType::Precalculated => {
            let cred_book = CredentialBookBuilder::<_>::build_precalculated_owned_book::<C>(
                core::iter::empty(),
                creds,
            );
            b.iter(|| {
                let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::with_capacity(TEST_BUFFER_SIZE);
                let arena = deserialization_arena!(&mut buffer);
                black_box(
                    deserialize_advertisement::<_, _, C>(arena, adv, &cred_book)
                        .map(|_| 0_u8)
                        .unwrap(),
                )
            });
        }
    }
}

fn add_des<I: SectionEncoder>(sb: &mut SectionBuilder<&mut up_adv::v0::serialize::AdvBuilder, I>) {
    sb.add_de(&TxPowerDataElement::from(TxPower::try_from(17).unwrap())).unwrap();
    sb.add_de(&GenericDataElement::try_from(100_u16.into(), &[0; 10]).unwrap()).unwrap();
}
criterion_group!(
    benches,
    deser_adv_v1_encrypted,
    deser_adv_v1_plaintext,
    deser_adv_v0_encrypted,
    deser_adv_v0_plaintext
);
criterion_main!(benches);

struct V0Identity {
    key_seed: [u8; 32],
    identity_token: V0IdentityToken,
}

impl V0Identity {
    /// Generate a new identity with random crypto material
    fn random<R: rand::Rng + rand::CryptoRng>(rng: &mut R) -> Self {
        Self {
            key_seed: rng.gen(),
            identity_token: V0IdentityToken::from(rng.gen::<[u8; V0_IDENTITY_TOKEN_LEN]>()),
        }
    }
    /// Convert this `V0Identity` into a Fixed discovery credential.
    fn into_discovery_credential<C: CryptoProvider>(self) -> FixedDiscoveryCredential {
        let hkdf = NpKeySeedHkdf::<C>::new(&self.key_seed);
        FixedDiscoveryCredential::new(
            self.key_seed,
            hkdf.v0_identity_token_hmac_key().calculate_hmac::<C>(self.identity_token.as_slice()),
        )
    }
}

struct V1Identity {
    key_seed: [u8; 32],
    identity_token: IdentityToken,
}

impl V1Identity {
    /// Generate a new identity with random crypto material
    fn random<C: CryptoProvider>(rng: &mut C::CryptoRng) -> Self {
        Self { key_seed: rng.gen(), identity_token: rng.gen() }
    }
    /// Convert this `V1Identity` into a `DiscoveryCredential`.
    fn into_discovery_credential<C: CryptoProvider>(self) -> DiscoveryCredential {
        let hkdf = NpKeySeedHkdf::<C>::new(&self.key_seed);

        DiscoveryCredential::new(
            self.key_seed,
            hkdf.v1_mic_short_salt_keys()
                .identity_token_hmac_key()
                .calculate_hmac::<C>(self.identity_token.as_slice()),
            hkdf.v1_mic_extended_salt_keys()
                .identity_token_hmac_key()
                .calculate_hmac::<C>(self.identity_token.as_slice()),
        )
    }
}

#[derive(strum_macros::EnumIter, Clone, Copy, Debug)]
enum CryptoMaterialType {
    MinFootprint,
    Precalculated,
}
