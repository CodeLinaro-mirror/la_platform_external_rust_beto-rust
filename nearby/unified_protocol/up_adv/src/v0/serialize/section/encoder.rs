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

use crate::credential::standard::BroadcastCredential;
use crate::header::VERSION_HEADER_V0;
use crate::v0::salt::{DeSalt, MultiSalt, ShortSalt, V1Salt};
use crate::v0::salt::{DeType, ExtendedSalt};
use crate::v0::{
    deserialize::SectionMic, identity_hint::IdentityHint, salt::Unsalted,
    serialize::section::header::SectionHeader, IdentityToken, IDENTITY_TOKEN_LEN,
};
use crypto_provider::{
    aes,
    aes::ctr::{AesCtr as _, AesCtrNonce, NonceAndCounter},
    hmac::Hmac,
    CryptoProvider, CryptoRng as _,
};
use np_hkdf::DerivedSectionKeys;

/// Everything needed to properly encode a section
pub trait SectionEncoder {
    /// How much space needs to be reserved after the DEs
    const SUFFIX_LEN: usize;

    /// The type of derived salt produced for a DE sharing a section with this identity.
    type DerivedSalt: Into<Option<DeSalt>>;

    /// Header to write at the start of the section contents
    fn header(&self) -> SectionHeader;

    /// Postprocess the contents of the section (the data after the section header byte), which will
    /// start with the contents of [Self::header()], and similarly end with
    /// [Self::SUFFIX_LEN] bytes, with DEs (if any) in the middle.
    ///
    /// `section_header_without_length` is the bytes of the section header up until but not
    /// including the length byte
    /// `section_len` is the length of the contents that come after the length byte which includes
    /// the de contents + the suffix. This is the length of `remaining_content_bytes` stored as an u8
    /// `remaining_content_bytes` are the bytes of the rest of the contents that come after section length
    fn postprocess<C: CryptoProvider>(
        &mut self,
        section_header_without_length: &mut [u8],
        section_len: u8,
        remaining_content_bytes: &mut [u8],
    );

    /// Produce a `Self::Output` salt for a DE.
    fn de_salt(&self, de_type: DeType) -> Self::DerivedSalt;
}

/// Encoder for plaintext data elements
#[derive(Debug)]
pub struct UnencryptedSectionEncoder;

impl UnencryptedSectionEncoder {}

impl SectionEncoder for UnencryptedSectionEncoder {
    const SUFFIX_LEN: usize = 0;

    type DerivedSalt = Unsalted;

    fn header(&self) -> SectionHeader {
        SectionHeader::unencrypted()
    }
    fn postprocess<C: CryptoProvider>(
        &mut self,
        _section_header_without_length: &mut [u8],
        _section_len: u8,
        _remaining_content_bytes: &mut [u8],
    ) {
        // no op
    }

    fn de_salt(&self, _de_offset: DeType) -> Self::DerivedSalt {
        Unsalted
    }
}

/// Encoder for plaintext data elements that supports derived salts
#[derive(Debug)]
pub struct UnencryptedSaltedSectionEncoder<S> {
    salt: S,
}

impl<S> UnencryptedSaltedSectionEncoder<S> {
    /// Build a [UnencryptedSaltedSectionEncoder] with the provided salt.
    pub fn new(salt: S) -> Self {
        Self { salt }
    }
}

impl<S: MicSectionEncoderSalt<DerivedSalt = DeSalt>> SectionEncoder
    for UnencryptedSaltedSectionEncoder<S>
{
    const SUFFIX_LEN: usize = 0;

    type DerivedSalt = DeSalt;

    fn header(&self) -> SectionHeader {
        SectionHeader::unencrypted()
    }

    fn postprocess<C: CryptoProvider>(
        &mut self,
        _section_header_without_length: &mut [u8],
        _section_len: u8,
        _remaining_content_bytes: &mut [u8],
    ) {
        // no op
    }

    fn de_salt(&self, de_type: DeType) -> Self::DerivedSalt {
        self.salt.derive_de_salt(de_type)
    }
}

/// Encrypts the data elements and protects integrity with a MIC using key material derived from
/// an UP identity.
pub struct MicEncryptedSectionEncoder<S> {
    pub(crate) salt: S,
    identity_token: IdentityToken,
    identity_hint: IdentityHint,
    aes_key: aes::Aes128Key,
    mic_hmac_key: np_hkdf::NpHmacSha256Key,
    adv_header_byte: u8,
}

impl<S: MicSectionEncoderSalt> MicEncryptedSectionEncoder<S> {
    /// Build a [MicEncryptedSectionEncoder] from the provided identity info.
    pub(crate) fn new<C: CryptoProvider>(
        salt: S,
        broadcast_credential: &BroadcastCredential,
    ) -> Self {
        let identity_token = broadcast_credential.identity_token();
        let identity_hint = broadcast_credential.identity_hint;
        let key_seed = broadcast_credential.key_seed();
        let key_seed_hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&key_seed);
        let aes_key = salt.derive_aes_key(&key_seed_hkdf);
        let mic_hmac_key = salt.derive_mic_hmac_key(&key_seed_hkdf);

        Self {
            salt,
            identity_token,
            identity_hint,
            aes_key,
            mic_hmac_key,
            adv_header_byte: VERSION_HEADER_V0,
        }
    }

    /// Build a [MicEncryptedSectionEncoder] from the provided identity info.
    /// Exposed outside of this crate for testing purposes only, since this
    /// does not handle the generation of random salts.
    pub fn new_with_salt<C: CryptoProvider>(
        salt: S,
        broadcast_credential: &BroadcastCredential,
    ) -> Self {
        Self::new::<C>(salt, broadcast_credential)
    }

    /// Sets the advertisement header byte to be used in MIC calculation.
    /// Defaults to `VERSION_HEADER_V0` (0x20).
    pub(crate) fn set_adv_header_byte(&mut self, byte: u8) {
        self.adv_header_byte = byte;
    }
}

impl MicEncryptedSectionEncoder<ExtendedSalt> {
    /// Build a [MicEncryptedSectionEncoder] from the provided identity
    /// info with a random v0 salt.
    pub fn new_random_salt<C: CryptoProvider>(
        rng: &mut C::CryptoRng,
        broadcast_credential: &BroadcastCredential,
    ) -> Self {
        Self::new::<C>(rng.gen(), broadcast_credential)
    }
}

impl MicEncryptedSectionEncoder<MultiSalt> {
    /// Build a [MicEncryptedSectionEncoder] from the provided identity
    /// info with a random v0 salt wrapped in [MultiSalt].
    ///
    /// Prefer [Self::new_random_salt] unless there is a need for the type
    /// parameter to be [MultiSalt].
    pub fn new_wrapped_salt<C: CryptoProvider>(
        rng: &mut C::CryptoRng,
        broadcast_credential: &BroadcastCredential,
    ) -> Self {
        Self::new::<C>(rng.gen::<ExtendedSalt>().into(), broadcast_credential)
    }
}

impl<S: MicSectionEncoderSalt> SectionEncoder for MicEncryptedSectionEncoder<S> {
    /// Length of mic
    const SUFFIX_LEN: usize = SectionMic::CONTENTS_LEN;

    type DerivedSalt = S::DerivedSalt;

    fn header(&self) -> SectionHeader {
        self.salt.header(&self.identity_token, self.identity_hint)
    }

    fn postprocess<C: CryptoProvider>(
        &mut self,
        section_header_without_length: &mut [u8],
        section_len: u8,
        remaining_contents: &mut [u8],
    ) {
        let nonce: AesCtrNonce = self.salt.compute_nonce::<C>();
        let mut cipher = C::AesCtr128::new(&self.aes_key, NonceAndCounter::from_nonce(nonce));

        let format_byte = section_header_without_length[0];

        let identity_token_start = section_header_without_length.len() - IDENTITY_TOKEN_LEN;
        let (_header_prefix, identity_token_bytes) =
            section_header_without_length.split_at_mut(identity_token_start);

        debug_assert!(identity_token_bytes.len() == IDENTITY_TOKEN_LEN);

        // Encrypt the identity token in place
        cipher.apply_keystream(identity_token_bytes);

        let start_of_mic = remaining_contents.len() - Self::SUFFIX_LEN;
        // rest of the ciphertext
        let (data_element_contents, mic) = remaining_contents.split_at_mut(start_of_mic);

        debug_assert!(mic.len() == Self::SUFFIX_LEN);

        // Encrypt the data elements in place
        cipher.apply_keystream(data_element_contents);

        // Calculate MAC
        let mut section_hmac = self.mic_hmac_key.build_hmac::<C>();
        section_hmac.update(&[self.adv_header_byte]);
        // section format
        section_hmac.update(&[format_byte]);
        // identity hint
        section_hmac.update(&[self.identity_hint.as_u8()]);
        // salt
        section_hmac.update(self.salt.into().as_slice());
        // nonce
        section_hmac.update(&nonce);
        // encrypted identity token
        section_hmac.update(identity_token_bytes);
        // section length
        section_hmac.update(&[section_len]);
        // rest of the ciphertext
        section_hmac.update(data_element_contents);

        // write truncated MIC
        mic.copy_from_slice(&section_hmac.finalize()[..SectionMic::CONTENTS_LEN]);
    }

    fn de_salt(&self, de_type: DeType) -> Self::DerivedSalt {
        self.salt.derive_de_salt(de_type)
    }
}

/// Behavior for salts used with MIC sections.
pub trait MicSectionEncoderSalt: V1Salt {
    /// The type of derived data produced, or `Unsalted` if no data can be derived.
    type DerivedSalt: Into<Option<DeSalt>>;

    /// Build the appropriate header for the type of salt used
    fn header(&self, identity_token: &IdentityToken, identity_hint: IdentityHint) -> SectionHeader;

    /// Derive a DE salt for the specified DE type.
    fn derive_de_salt(&self, de_type: DeType) -> Self::DerivedSalt;

    /// Derive the AES key  suitable for this salt type
    fn derive_aes_key<C: CryptoProvider>(&self, hkdf: &np_hkdf::NpKeySeedHkdf<C>)
        -> aes::Aes128Key;

    /// Derive the MIC HMAC key suitable for this salt type
    fn derive_mic_hmac_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> np_hkdf::NpHmacSha256Key;
}

impl MicSectionEncoderSalt for ExtendedSalt {
    type DerivedSalt = DeSalt;
    fn header(&self, identity_token: &IdentityToken, identity_hint: IdentityHint) -> SectionHeader {
        SectionHeader::encrypted_mic_encrypted(identity_token, identity_hint)
    }

    fn derive_de_salt(&self, de_type: DeType) -> Self::DerivedSalt {
        DeSalt { salt: *self, de_type }
    }

    fn derive_aes_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> aes::Aes128Key {
        hkdf.v1_mic_extended_salt_keys().aes_key()
    }

    fn derive_mic_hmac_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> np_hkdf::NpHmacSha256Key {
        hkdf.v1_mic_extended_salt_keys().mic_hmac_key()
    }
}

// TODO is this impl used?
impl MicSectionEncoderSalt for ShortSalt {
    type DerivedSalt = Unsalted;

    fn header(&self, identity_token: &IdentityToken, identity_hint: IdentityHint) -> SectionHeader {
        SectionHeader::encrypted_mic_short_salt(*self, identity_token, identity_hint)
    }

    fn derive_de_salt(&self, _de_type: DeType) -> Self::DerivedSalt {
        Unsalted
    }

    fn derive_aes_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> aes::Aes128Key {
        hkdf.v1_mic_short_salt_keys().aes_key()
    }

    fn derive_mic_hmac_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> np_hkdf::NpHmacSha256Key {
        hkdf.v1_mic_short_salt_keys().mic_hmac_key()
    }
}

impl MicSectionEncoderSalt for MultiSalt {
    type DerivedSalt = Option<DeSalt>;

    fn header(&self, identity_token: &IdentityToken, identity_hint: IdentityHint) -> SectionHeader {
        match self {
            MultiSalt::Short(s) => {
                SectionHeader::encrypted_mic_short_salt(*s, identity_token, identity_hint)
            }
            MultiSalt::Derived(_) => {
                SectionHeader::encrypted_mic_encrypted(identity_token, identity_hint)
            }
        }
    }

    fn derive_de_salt(&self, de_type: DeType) -> Self::DerivedSalt {
        match self {
            MultiSalt::Short(_) => None,
            MultiSalt::Derived(s) => Some(DeSalt { salt: *s, de_type }),
        }
    }

    fn derive_aes_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> aes::Aes128Key {
        match self {
            MultiSalt::Short(_) => hkdf.v1_mic_short_salt_keys().aes_key(),
            MultiSalt::Derived(_) => hkdf.v1_mic_extended_salt_keys().aes_key(),
        }
    }

    fn derive_mic_hmac_key<C: CryptoProvider>(
        &self,
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
    ) -> np_hkdf::NpHmacSha256Key {
        match self {
            MultiSalt::Short(_) => hkdf.v1_mic_short_salt_keys().mic_hmac_key(),
            MultiSalt::Derived(_) => hkdf.v1_mic_extended_salt_keys().mic_hmac_key(),
        }
    }
}
