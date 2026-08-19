// Copyright 2022 Google LLC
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

//! Deserialization for Standard advertisement contents
#[cfg(any(test, feature = "alloc"))]
use alloc::vec::Vec;

use core::{array::TryFromSliceError, fmt::Debug};

use crate::{
    array_vec::ArrayVecOption,
    buffer::AdvBuffer,
    credential::{
        book::CredentialBook,
        matched::{HasIdentityMatch, MatchedCredential, WithMatchedCredential},
        standard::{DiscoveryCryptoMaterial, Standard},
    },
    deserialization_arena::{ArenaOutOfSpace, DeserializationArena, DeserializationArenaAllocator},
    header::V0AdvHeader,
    v0::{
        deserialize::{
            data_element::{
                DataElementDeserializationResult, DataElementDeserializingIterator,
                DataElementParsingIterator,
            },
            encrypted_section::{
                DeserializationError, MicVerificationError, SectionIdentityResolutionContents,
            },
            section::intermediate::{
                parse_sections, CiphertextSection, IntermediateSection, PlaintextSection,
            },
        },
        salt::MultiSalt,
        IdentityToken, UP_ADV_MAX_SECTION_COUNT,
    },
    AdvDeserializationError, AdvDeserializationErrorDetailsHazmat,
};

#[cfg(any(test, feature = "alloc"))]
use crate::v0::deserialize::data_element::{DataElement, DataElementParseError};

use crypto_provider::CryptoProvider;

#[cfg(test)]
mod tests;

pub mod data_element;
pub(crate) mod encrypted_section;
pub(crate) mod fixed_format;
/// Define Section of Presence Standard Spec.
pub mod section;

/// Specialized URI payloads deserialization
#[cfg(any(feature = "alloc", test))]
pub mod uri_payloads;
#[cfg(any(feature = "alloc", test))]
pub use uri_payloads::{UriPayloadAdvParser, UriPayloadParseError};

pub(crate) use fixed_format::{deser_decrypt_fixed_format, deser_unencrypted_fixed_format};
pub use fixed_format::{EncryptedFixedFormatContents, UnencryptedFixedFormatContents};

/// Provides deserialization APIs which expose more of the internals, suitable for use only in
/// dev tools.
#[cfg(feature = "devtools")]
pub mod dev_tools;

/// Deserialize and decrypt the contents of a v1 adv after the version header
pub(crate) fn deser_decrypt<'adv, 'cred, B, A, P>(
    arena: DeserializationArena<'adv, A>,
    cred_book: &'cred B,
    remaining: &'adv [u8],
    header: V0AdvHeader,
) -> Result<AdvertisementContents<'adv, B::Matched>, AdvDeserializationError>
where
    B: CredentialBook<'cred>,
    A: AdvBuffer,
    P: CryptoProvider,
{
    let mut sections_in_processing =
        SectionsInProcessing::<'_, B::Matched>::from_advertisement_contents::<P>(
            header, remaining,
        )?;

    let mut allocator = arena.into_allocator();

    // Hot loop
    // We assume that iterating credentials is more expensive than iterating sections
    for (crypto_material, match_data) in cred_book.standard_iter() {
        sections_in_processing
            .try_decrypt_with_credential::<_, P>(&mut allocator, crypto_material, match_data)
            .expect(concat!(
                "Should not run out of space because DeserializationArenaAllocator is big ",
                "enough to hold a single advertisement, and we exit immediately upon ",
                "successful decryption",
            ));
        if sections_in_processing.resolved_all_identities() {
            // No need to consider the other credentials
            break;
        }
    }
    Ok(sections_in_processing.finished_with_decryption_attempts())
}

/// A section deserialized from a Standard advertisement.
pub trait Section<'adv> {
    /// Iterator over the data elements in a section.
    fn iter_data_elements(&self) -> DataElementParsingIterator<'adv>;

    /// An iterator which attempts to deserialize the data elements
    /// in a section to some target type implementing [`DataElementDeserializationResult`].
    fn iter_deserialize_data_elements<F: DataElementDeserializationResult<'adv>>(
        &self,
    ) -> DataElementDeserializingIterator<'adv, F> {
        DataElementDeserializingIterator::<'adv, F>::from(self.iter_data_elements())
    }

    /// Collects the data elements into a vector, eagerly catching and resolving any errors during
    /// parsing.
    #[cfg(any(test, feature = "alloc"))]
    fn collect_data_elements(&self) -> Result<Vec<DataElement<'adv>>, DataElementParseError>
    where
        Self: Sized,
    {
        self.iter_data_elements().collect()
    }
}

/// Fully-parsed and verified decrypted contents from an encrypted section.
#[derive(Debug, PartialEq, Eq)]
pub struct DecryptedSection<'adv> {
    verification_mode: VerificationMode,
    identity_token: IdentityToken,
    salt: MultiSalt,
    /// Decrypted DE data, excluding any encoder suffix
    plaintext: &'adv [u8],
}

impl<'adv> DecryptedSection<'adv> {
    fn new(
        verification_mode: VerificationMode,
        salt: MultiSalt,
        identity_token: IdentityToken,
        plaintext: &'adv [u8],
    ) -> Self {
        Self { verification_mode, identity_token, salt, plaintext }
    }

    /// The verification mode used in the section.
    pub fn verification_mode(&self) -> VerificationMode {
        self.verification_mode
    }

    /// The identity token extracted from the section
    pub fn identity_token(&self) -> &IdentityToken {
        &self.identity_token
    }

    /// The salt used for decryption of this section.
    pub fn salt(&self) -> &MultiSalt {
        &self.salt
    }
}

impl HasIdentityMatch for DecryptedSection<'_> {
    type Version = Standard;
    fn identity_token(&self) -> IdentityToken {
        self.identity_token
    }
}

impl<'adv> Section<'adv> for DecryptedSection<'adv> {
    fn iter_data_elements(&self) -> DataElementParsingIterator<'adv> {
        let maybe_extended_salt = match self.salt() {
            MultiSalt::Derived(x) => Some(x),
            _ => None,
        };
        DataElementParsingIterator::new(self.plaintext, maybe_extended_salt.copied())
    }
}

/// Errors that can occur when deserializing a section
/// of a Standard advertisement.
#[derive(Debug, PartialEq, Eq)]
pub enum SectionDeserializeError {
    /// The credential supplied did not match the section's identity data
    IncorrectCredential,
    /// Section data is malformed
    ParseError,
    /// The given arena is not large enough to hold the decrypted contents
    ArenaOutOfSpace,
}

impl From<DeserializationError<MicVerificationError>> for SectionDeserializeError {
    fn from(mic_deserialization_error: DeserializationError<MicVerificationError>) -> Self {
        match mic_deserialization_error {
            DeserializationError::VerificationError(MicVerificationError::MicMismatch) => {
                Self::IncorrectCredential
            }
            DeserializationError::ArenaOutOfSpace => Self::ArenaOutOfSpace,
        }
    }
}

/// A ciphertext section which has not yet been resolved to an identity. This will cache the
/// calculation of `SectionIdentityResolutionContents` on first use for speedy identity-resolution.
struct ResolvableCiphertextSection<'a> {
    identity_resolution_contents: Option<SectionIdentityResolutionContents>,
    ciphertext_section: CiphertextSection<'a>,
}

impl<'a> ResolvableCiphertextSection<'a> {
    fn from_section(ciphertext_section: CiphertextSection<'a>) -> Self {
        Self { identity_resolution_contents: None, ciphertext_section }
    }

    /// Get the identity resolution contents. They will be calculated on the first call to this
    /// method and cached for further calls.
    fn identity_resolution_contents<C: CryptoProvider>(
        &mut self,
    ) -> &SectionIdentityResolutionContents {
        self.identity_resolution_contents
            .get_or_insert_with(|| self.ciphertext_section.identity_resolution_contents::<C>())
    }
}

/// A collection of possibly-deserialized sections which are separated according
/// to whether/not they're intermediate encrypted sections (of either type)
/// or fully-deserialized, with a running count of the number of malformed sections.
/// Each potentially-valid section is tagged with a 0-based index derived from the original
/// section ordering as they appeared within the original advertisement to ensure
/// that the fully-deserialized advertisement may be correctly reconstructed.
struct SectionsInProcessing<'adv, M: MatchedCredential> {
    deserialized_sections:
        ArrayVecOption<(usize, DeserializedSection<'adv, M>), { UP_ADV_MAX_SECTION_COUNT }>,
    encrypted_sections:
        ArrayVecOption<(usize, ResolvableCiphertextSection<'adv>), { UP_ADV_MAX_SECTION_COUNT }>,
    malformed_sections_count: usize,
    is_wakeup: bool,
    fixed_identity_hash: Option<[u8; crate::header::V0_HEADER_HASH_LEN]>,
}

impl<'adv, M: MatchedCredential> SectionsInProcessing<'adv, M> {
    /// Attempts to parse a Standard advertisement's contents after the version header
    /// into a collection of not-yet-fully-deserialized sections which may
    /// require credentials to be decrypted.
    fn from_advertisement_contents<P: CryptoProvider>(
        header: V0AdvHeader,
        remaining: &'adv [u8],
    ) -> Result<Self, AdvDeserializationError> {
        let is_wakeup = header.is_wakeup();
        let fixed_identity_hash = header.fixed_identity_hash();
        let int_sections = parse_sections::<P>(header, remaining).map_err(|_| {
            AdvDeserializationError::ParseError {
                details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
            }
        })?;
        let mut deserialized_sections = ArrayVecOption::default();
        let mut encrypted_sections = ArrayVecOption::default();
        // keep track of ordering for later sorting during `self.finished_with_decryption_attempts()`.
        for (idx, s) in int_sections.into_iter().enumerate() {
            match s {
                IntermediateSection::Plaintext(p) => {
                    deserialized_sections.push((idx, DeserializedSection::Plaintext(p)))
                }
                IntermediateSection::Ciphertext(ciphertext_section) => {
                    encrypted_sections
                        .push((idx, ResolvableCiphertextSection::from_section(ciphertext_section)));
                }
            }
        }
        Ok(Self {
            deserialized_sections,
            encrypted_sections,
            malformed_sections_count: 0,
            is_wakeup,
            fixed_identity_hash,
        })
    }

    /// Returns true iff we have resolved all sections to identities.
    fn resolved_all_identities(&self) -> bool {
        self.encrypted_sections.is_empty()
    }

    /// Runs through all of the encrypted sections in processing, and attempts
    /// to use the given credential to decrypt them. Suitable for situations
    /// where iterating over credentials is relatively slow compared to
    /// the cost of iterating over sections-in-memory.
    fn try_decrypt_with_credential<C: DiscoveryCryptoMaterial, P: CryptoProvider>(
        &mut self,
        arena: &mut DeserializationArenaAllocator<'adv>,
        crypto_material: C,
        match_data: M,
    ) -> Result<(), ArenaOutOfSpace> {
        let cred_hint = crypto_material.identity_hint();
        let mut i = 0;
        while i < self.encrypted_sections.len() {
            let (section_idx, ref mut section) = self.encrypted_sections[i];

            // Optimization: First check for identity hint match, skip if section hint is populated and there's no match.
            // We can skip the matching if the hint value is 0x00.
            let section_hint = match &section.ciphertext_section {
                CiphertextSection::MicEncrypted(m) => m.contents.identity_hint(),
            };

            if cred_hint.as_u8() != 0 && section_hint.as_u8() != 0 && cred_hint != section_hint {
                // Try again with another section
                i += 1;
                continue;
            }

            // Fast-path: Check for an identity match, ignore if there's no identity match.
            let identity_resolution_material = match &section.ciphertext_section {
                CiphertextSection::MicEncrypted(m) => match m.contents.salt {
                    MultiSalt::Short(_) => crypto_material
                        .mic_short_salt_identity_resolution_material::<P>()
                        .into_raw_resolution_material(),
                    MultiSalt::Derived(_) => crypto_material
                        .mic_extended_salt_identity_resolution_material::<P>()
                        .into_raw_resolution_material(),
                },
            };
            match section
                .identity_resolution_contents::<P>()
                .try_match::<P>(&identity_resolution_material)
            {
                None => {
                    // Try again with another section
                    i += 1;
                    continue;
                }
                Some(identity_match) => {
                    // The identity matched, so now we need to more closely scrutinize
                    // the provided ciphertext. Try to decrypt and parse the section.
                    let deserialization_result = match &section.ciphertext_section {
                        CiphertextSection::MicEncrypted(c) => c
                            .try_deserialize(arena, identity_match, &crypto_material)
                            .map_err(SectionDeserializeError::from),
                    };
                    match deserialization_result {
                        Ok(s) => {
                            self.deserialized_sections.push((
                                section_idx,
                                DeserializedSection::Decrypted(WithMatchedCredential::new(
                                    match_data.clone(),
                                    crypto_material.metadata_nonce::<P>(),
                                    s,
                                )),
                            ));
                        }
                        Err(e) => match e {
                            SectionDeserializeError::IncorrectCredential => {
                                // keep it around to try with another credential
                                i += 1;
                                continue;
                            }
                            SectionDeserializeError::ParseError => {
                                // the credential worked, but the section itself was bogus
                                self.malformed_sections_count += 1;
                            }
                            SectionDeserializeError::ArenaOutOfSpace => {
                                return Err(ArenaOutOfSpace);
                            }
                        },
                    }
                    // By default, if we have an identity match, assume that decrypting the section worked,
                    // or that the section was somehow invalid.
                    // We don't care about maintaining order, so use O(1) remove
                    let _ = self.encrypted_sections.swap_remove(i);
                    // don't advance i -- it now points to a new element
                }
            }
        }
        Ok(())
    }

    /// Packages the current state of the deserialization process into a
    /// `AdvertisementContents` representing a fully-deserialized Standard advertisement.
    ///
    /// This method should only be called after all sections were either successfully
    /// decrypted or have had all relevant credentials checked against
    /// them without obtaining a successful identity-match and/or subsequent
    /// cryptographic verification of the section contents.
    fn finished_with_decryption_attempts(mut self) -> AdvertisementContents<'adv, M> {
        // Invalid sections = malformed sections + number of encrypted sections
        // which we could not manage to decrypt with any of our credentials
        let invalid_sections_count = self.malformed_sections_count + self.encrypted_sections.len();

        // Put the deserialized sections back into the original ordering for
        // the returned `AdvertisementContents`
        // (Note: idx is unique, so unstable sort is ok)
        self.deserialized_sections.sort_unstable_by_key(|(idx, _section)| *idx);
        let ordered_sections = self.deserialized_sections.into_iter().map(|(_idx, s)| s).collect();
        AdvertisementContents::new(
            ordered_sections,
            invalid_sections_count,
            self.is_wakeup,
            self.fixed_identity_hash,
        )
    }
}

/// The contents of a deserialized and decrypted Standard advertisement.
#[derive(Debug, PartialEq, Eq)]
pub struct AdvertisementContents<'adv, M: MatchedCredential> {
    sections: ArrayVecOption<DeserializedSection<'adv, M>, { UP_ADV_MAX_SECTION_COUNT }>,
    invalid_sections: usize,
    is_wakeup: bool,
    fixed_identity_hash: Option<[u8; crate::header::V0_HEADER_HASH_LEN]>,
}

impl<'adv, M: MatchedCredential> AdvertisementContents<'adv, M> {
    fn new(
        sections: ArrayVecOption<DeserializedSection<'adv, M>, { UP_ADV_MAX_SECTION_COUNT }>,
        invalid_sections: usize,
        is_wakeup: bool,
        fixed_identity_hash: Option<[u8; crate::header::V0_HEADER_HASH_LEN]>,
    ) -> Self {
        Self { sections, invalid_sections, is_wakeup, fixed_identity_hash }
    }

    /// Returns the fixed identity hash if present in the header.
    pub fn fixed_identity_hash(&self) -> Option<[u8; crate::header::V0_HEADER_HASH_LEN]> {
        self.fixed_identity_hash
    }

    /// Destructures this Standard advertisement into just the sections
    /// which could be successfully deserialized and decrypted
    pub fn into_sections(
        self,
    ) -> ArrayVecOption<DeserializedSection<'adv, M>, { UP_ADV_MAX_SECTION_COUNT }> {
        self.sections
    }

    /// The sections that could be successfully deserialized and decrypted
    pub fn sections(&self) -> impl ExactSizeIterator<Item = &DeserializedSection<'_, M>> {
        self.sections.iter()
    }

    /// The number of sections that could not be parsed or decrypted.
    pub fn invalid_sections_count(&self) -> usize {
        self.invalid_sections
    }

    /// Returns `true` if this is a wakeup advertisement.
    pub fn is_wakeup(&self) -> bool {
        self.is_wakeup
    }
}

/// Advertisement content that was either already plaintext or has been decrypted.
#[derive(Debug, PartialEq, Eq)]
pub enum DeserializedSection<'adv, M: MatchedCredential> {
    /// Section that was plaintext in the original advertisement
    Plaintext(PlaintextSection<'adv>),
    /// Section that was ciphertext in the original advertisement, and has been decrypted
    /// with the credential in the [MatchedCredential]
    Decrypted(WithMatchedCredential<M, DecryptedSection<'adv>>),
}

// Allow easy DE iteration if the user doesn't care which kind of section it is
impl<'adv, M: MatchedCredential> Section<'adv> for DeserializedSection<'adv, M> {
    fn iter_data_elements(&self) -> DataElementParsingIterator<'adv> {
        match self {
            DeserializedSection::Plaintext(p) => p.iter_data_elements(),
            DeserializedSection::Decrypted(d) => d.contents().iter_data_elements(),
        }
    }
}

/// The level of integrity protection in an encrypted section
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VerificationMode {
    /// A symmetric MIC (message integrity code aka message authentication code) was verified.
    ///
    /// Since this is a symmetric operation, holders of the key material needed to verify a MIC
    /// can also forge MICs.
    Mic,
}

#[derive(PartialEq, Eq, Debug)]
pub(crate) struct SectionMic {
    mic: [u8; Self::CONTENTS_LEN],
}

impl SectionMic {
    /// 16-byte MIC
    pub(crate) const CONTENTS_LEN: usize = 16;
}

impl From<[u8; 16]> for SectionMic {
    fn from(value: [u8; 16]) -> Self {
        SectionMic { mic: value }
    }
}

impl TryFrom<&[u8]> for SectionMic {
    type Error = TryFromSliceError;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        let fixed_bytes: [u8; SectionMic::CONTENTS_LEN] = value.try_into()?;
        Ok(Self { mic: fixed_bytes })
    }
}

fn hi_bit_set(b: u8) -> bool {
    b & 0x80 > 0
}
