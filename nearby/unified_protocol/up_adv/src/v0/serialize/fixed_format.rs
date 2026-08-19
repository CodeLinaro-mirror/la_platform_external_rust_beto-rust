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

//! Serialization for Standard fixed format advertisements.

extern crate alloc;

use crate::credential::fixed::FixedBroadcastCredential;
use crate::header::{BroadcastVersion, FixedFormatType};
use crate::ArrayVec;
use alloc::vec::Vec;
use crypto_provider::CryptoProvider;
use ldt::LdtCipher;

/// Error when building encrypted fixed format advertisement
#[derive(Debug, PartialEq, Eq)]
pub enum EncryptedFixFormatBuildError {
    /// Maximum of 2 Service IDs allowed
    TooManyServiceIds,
}

const ENCRYPTED_FIXED_FORMAT_ADV_CAPACITY: usize = 24;
const ENCRYPTED_FIXED_FORMAT_PLAINTEXT_LEN: usize = 20; // 14 bytes identity token + 6 bytes payload
const ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN: usize = 14;
const ENCRYPTED_FIXED_FORMAT_PAYLOAD_LEN: usize = 6;
const EMPTY_SERVICE_ID: u16 = 0xFFFF;
/// Maximum number of service IDs supported in the encrypted fixed format payload.
pub const MAX_SUPPORTED_SERVICE_IDS: usize = 2;

/// Builder for Standard Encrypted Fixed Format advertisement.
pub struct EncryptedFixFormatAdvBuilder<C: CryptoProvider> {
    encoder: LdtFixFormatEncoder<C>,
    identity_token: [u8; ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN],
    psm: u16,
    service_ids: ArrayVec<[u16; MAX_SUPPORTED_SERVICE_IDS]>,
    is_on_lost: bool,
}

impl<C: CryptoProvider> EncryptedFixFormatAdvBuilder<C> {
    /// Create a new builder with the required fields
    pub fn new(
        encoder: LdtFixFormatEncoder<C>,
        identity_token: [u8; ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN],
        psm: u16,
        primary_service_id: u16,
    ) -> Self {
        let mut service_ids = ArrayVec::new();
        // ArrayVec capacity is MAX_SUPPORTED_SERVICE_IDS, so this will never fail
        let _ = service_ids.try_push(primary_service_id);

        Self { encoder, identity_token, psm, service_ids, is_on_lost: false }
    }

    /// Create a new builder for an OnLost advertisement (no service IDs; filled with 0xFFFF).
    pub fn new_on_lost(
        encoder: LdtFixFormatEncoder<C>,
        identity_token: [u8; ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN],
    ) -> Self {
        Self { encoder, identity_token, psm: 0, service_ids: ArrayVec::new(), is_on_lost: true }
    }

    /// Optionally adds a secondary service ID
    pub fn try_add_service_id(&mut self, id: u16) -> Result<(), EncryptedFixFormatBuildError> {
        if self.is_on_lost || self.service_ids.len() >= MAX_SUPPORTED_SERVICE_IDS {
            return Err(EncryptedFixFormatBuildError::TooManyServiceIds);
        }
        let _ = self.service_ids.try_push(id);
        Ok(())
    }

    /// Assemble and encrypt the advertisement
    pub fn into_advertisement(mut self) -> Result<Vec<u8>, ldt::LdtError> {
        let mut data = Vec::with_capacity(ENCRYPTED_FIXED_FORMAT_ADV_CAPACITY);

        let version = BroadcastVersion::V0 {
            has_fixed_identity_hash: false,
            has_root_salt: false,
            is_wakeup: false,
            fixed_format: FixedFormatType::Encrypted,
        };
        data.push(version.to_byte());

        data.push(0); // Identity hint is always 0 for fixed format
        data.extend_from_slice(&self.encoder.salt.bytes());

        let mut plaintext = [0u8; ENCRYPTED_FIXED_FORMAT_PLAINTEXT_LEN];
        plaintext[..ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN]
            .copy_from_slice(&self.identity_token);

        self.service_ids.sort_unstable();

        let sid1 = self.service_ids.first().copied().unwrap_or(EMPTY_SERVICE_ID);
        let sid2 = self.service_ids.get(1).copied().unwrap_or(EMPTY_SERVICE_ID);

        let mut payload = [0u8; ENCRYPTED_FIXED_FORMAT_PAYLOAD_LEN];
        payload[0..2].copy_from_slice(&self.psm.to_le_bytes());
        payload[2..4].copy_from_slice(&sid1.to_le_bytes());
        payload[4..6].copy_from_slice(&sid2.to_le_bytes());

        plaintext[ENCRYPTED_FIXED_FORMAT_IDENTITY_TOKEN_LEN..ENCRYPTED_FIXED_FORMAT_PLAINTEXT_LEN]
            .copy_from_slice(&payload);

        self.encoder.encrypt(&mut plaintext)?;

        data.extend_from_slice(&plaintext);

        Ok(data)
    }
}

/// Encoder used for fixed format packets that encrypts the payload
/// and identity token using LDT XTS-AES-128.
pub struct LdtFixFormatEncoder<C: CryptoProvider> {
    salt: ldt_np_adv::V0Salt,
    ldt_enc: ldt_np_adv::NpLdtEncryptCipher<C>,
}

impl<C: CryptoProvider> LdtFixFormatEncoder<C> {
    /// Build an `LdtFixFormatEncoder` for the provided salt and
    /// broadcast crypto-materials.
    pub fn new(salt: ldt_np_adv::V0Salt, broadcast_cred: &FixedBroadcastCredential) -> Self {
        let key_seed = broadcast_cred.key_seed();
        let key_seed_hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&key_seed);
        let ldt_key = key_seed_hkdf.v0_ldt_key();
        let ldt_enc = ldt_np_adv::NpLdtEncryptCipher::<C>::new(&ldt_key);

        Self { salt, ldt_enc }
    }

    /// Encrypt the fixed format payload using the generated LDT cipher and salt padder.
    pub fn encrypt(&self, buf: &mut [u8]) -> Result<(), ldt::LdtError> {
        let padder = ldt_np_adv::salt_padder::<C>(self.salt);
        self.ldt_enc.encrypt(buf, &padder)
    }
}

const UNENCRYPTED_FIXED_FORMAT_ADV_CAPACITY: usize = 24;
/// Maximum device name length supported in the unencrypted fixed format payload.
pub const MAX_UNENCRYPTED_DEVICE_NAME_LEN: usize = 14;
/// Length of broadcast session ID for short unencrypted fixed format advertisements (4 bytes).
pub const SHORT_BROADCAST_SESSION_ID_LEN: usize = 4;

/// Builder for V1 Unencrypted Fixed Format advertisement (24 bytes total).
///
/// Layout per protocol spec Section 2.1.8.3:
/// - 1 byte: V1 Version Header
/// - 2 bytes: L2CAP PSM (`u16` LE)
/// - 4 bytes: Session ID (`[u8; 4]`)
/// - 2 bytes: Service ID (`u16` LE, `0xFFFF` indicates OnLost)
/// - 15 bytes: Device Information field (1 byte header + 14 bytes zero-padded/truncated UTF-8 name)
pub struct UnencryptedFixFormatAdvBuilder<'a> {
    psm: u16,
    session_id: [u8; SHORT_BROADCAST_SESSION_ID_LEN],
    service_id: u16,
    device_type: crate::shared_data::DeviceType,
    device_name: &'a str,
}

impl<'a> UnencryptedFixFormatAdvBuilder<'a> {
    /// Create a new builder with the required fields.
    pub fn new(
        psm: u16,
        session_id: [u8; SHORT_BROADCAST_SESSION_ID_LEN],
        service_id: u16,
        device_type: crate::shared_data::DeviceType,
        device_name: &'a str,
    ) -> Self {
        Self { psm, session_id, service_id, device_type, device_name }
    }

    /// Create a new builder for an OnLost advertisement (PSM=0, service_id=0xFFFF, empty device info name).
    pub fn new_on_lost(session_id: [u8; SHORT_BROADCAST_SESSION_ID_LEN]) -> Self {
        Self {
            psm: 0,
            session_id,
            service_id: EMPTY_SERVICE_ID,
            device_type: crate::shared_data::DeviceType::Unknown,
            device_name: "",
        }
    }

    /// Assemble the unencrypted fixed format advertisement (24 bytes).
    pub fn into_advertisement(self) -> Vec<u8> {
        let mut data = Vec::with_capacity(UNENCRYPTED_FIXED_FORMAT_ADV_CAPACITY);

        // Header byte (0x23: Extended version 1 + FixedFormatType::Unencrypted)
        let version = BroadcastVersion::V0 {
            has_fixed_identity_hash: false,
            has_root_salt: false,
            is_wakeup: false,
            fixed_format: FixedFormatType::Unencrypted,
        };
        data.push(version.to_byte());

        // PSM, Session ID, and Service ID
        data.extend_from_slice(&self.psm.to_le_bytes());
        data.extend_from_slice(&self.session_id);
        data.extend_from_slice(&self.service_id.to_le_bytes());

        // 15-byte Device Information field per spec:
        // - Truncate name at UTF-8 boundary if > 14 bytes and set truncation flag bit 0
        // - Right-pad with zeros (0x00) if shorter than 14 bytes
        let (name_to_write, is_name_truncated) =
            crate::helpers::truncate_device_name(self.device_name, MAX_UNENCRYPTED_DEVICE_NAME_LEN);

        let mut header_byte = (u8::from(self.device_type)) << 4;
        if is_name_truncated {
            header_byte |= 0x01; // Bit 0 set indicates name was truncated
        }
        data.push(header_byte);

        // Fill 14-byte device name field with UTF-8 bytes and zero padding
        let mut device_name_bytes = [0u8; MAX_UNENCRYPTED_DEVICE_NAME_LEN];
        device_name_bytes[..name_to_write.len()].copy_from_slice(name_to_write.as_bytes());
        data.extend_from_slice(&device_name_bytes);

        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_data::DeviceType;

    #[test]
    fn test_unencrypted_fixed_format_serialize_normal() {
        let session_id = [1, 2, 3, 4];
        let builder = UnencryptedFixFormatAdvBuilder::new(
            0x1234,
            session_id,
            0x5678,
            DeviceType::Phone,
            "test_dev",
        );
        let adv = builder.into_advertisement();

        assert_eq!(adv.len(), 24);
        assert_eq!(adv[0], 0x03);
        assert_eq!(&adv[1..3], &0x1234u16.to_le_bytes());
        assert_eq!(&adv[3..7], &[1, 2, 3, 4]);
        assert_eq!(&adv[7..9], &0x5678u16.to_le_bytes());
        // DeviceType::Phone is 1 -> bits 4-7 = 0x10, not truncated -> bit 0 = 0
        assert_eq!(adv[9], 0x10);
        assert_eq!(&adv[10..18], b"test_dev");
        assert_eq!(&adv[18..24], &[0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn test_unencrypted_fixed_format_serialize_on_lost() {
        let session_id = [10, 20, 30, 40];
        let builder = UnencryptedFixFormatAdvBuilder::new_on_lost(session_id);
        let adv = builder.into_advertisement();

        assert_eq!(adv.len(), 24);
        assert_eq!(adv[0], 0x03);
        assert_eq!(&adv[1..3], &[0, 0]);
        assert_eq!(&adv[3..7], &[10, 20, 30, 40]);
        assert_eq!(&adv[7..9], &0xFFFFu16.to_le_bytes());
        assert_eq!(adv[9], 0x00);
        assert_eq!(&adv[10..24], &[0u8; 14]);
    }

    #[test]
    fn test_unencrypted_fixed_format_serialize_truncation() {
        let session_id = [1, 2, 3, 4];
        let builder = UnencryptedFixFormatAdvBuilder::new(
            0,
            session_id,
            1,
            DeviceType::Tablet,
            "VeryLongDeviceNameThatExceeds14Bytes",
        );
        let adv = builder.into_advertisement();

        assert_eq!(adv.len(), 24);
        // DeviceType::Tablet is 2 -> bits 4-7 = 0x20, truncated -> bit 0 = 1 => 0x21
        assert_eq!(adv[9], 0x21);
        assert_eq!(&adv[10..24], b"VeryLongDevice");
    }
}
