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

//! Deserialization for Standard fixed format advertisements.

use crate::{
    buffer::AdvBuffer,
    credential::{
        book::CredentialBook,
        matched::{HasIdentityMatch, MatchedCredential, WithMatchedCredential},
    },
    deserialization_arena::DeserializationArena,
    header::FixedFormatType,
    AdvDeserializationError, AdvDeserializationErrorDetailsHazmat, ArrayVec,
};

use crypto_provider::CryptoProvider;

/// Total length of an encrypted fixed format advertisement.
pub const ENCRYPTED_FIXED_FORMAT_ADV_LEN: usize = 23;

/// Fixed 6-byte payload containing PSM and 2 Service IDs
pub const ENCRYPTED_FIXED_FORMAT_PAYLOAD_LEN: usize = 6;

const EMPTY_SERVICE_ID: u16 = 0xFFFF;
/// Maximum number of service IDs supported in the encrypted fixed format payload.
pub const MAX_SUPPORTED_SERVICE_IDS: usize = 2;

/// Parsed contents of an encrypted fixed format payload
#[derive(Debug, PartialEq, Eq)]
pub struct ParsedFixedFormatPayload {
    /// The L2CAP PSM value. 0 means not present.
    pub psm: u16,
    /// Up to 2 valid Service IDs
    pub service_ids: ArrayVec<[u16; MAX_SUPPORTED_SERVICE_IDS]>,
}

/// Fully-parsed and verified decrypted contents from a fixed format advertisement.
#[derive(Debug, PartialEq, Eq)]
pub struct EncryptedFixedFormatContents<M: MatchedCredential> {
    format_type: FixedFormatType,
    matched_credential: WithMatchedCredential<M, FixedDecryptedAdv>,
}

impl<M: MatchedCredential> EncryptedFixedFormatContents<M> {
    /// Returns the matched credential and the decrypted payload.
    pub fn matched_credential(&self) -> &WithMatchedCredential<M, FixedDecryptedAdv> {
        &self.matched_credential
    }

    /// Returns the format type.
    pub fn format_type(&self) -> FixedFormatType {
        self.format_type
    }
}

/// The inner decrypted section for fixed format.
#[derive(Debug, PartialEq, Eq)]
pub struct FixedDecryptedAdv {
    identity_token: ldt_np_adv::V0IdentityToken,
    salt: ldt_np_adv::V0Salt,
    payload: [u8; ENCRYPTED_FIXED_FORMAT_PAYLOAD_LEN],
}

impl FixedDecryptedAdv {
    /// Returns the identity token.
    pub fn identity_token(&self) -> &ldt_np_adv::V0IdentityToken {
        &self.identity_token
    }

    /// Returns the salt.
    pub fn salt(&self) -> &ldt_np_adv::V0Salt {
        &self.salt
    }

    /// Returns the decrypted payload.
    pub fn payload(&self) -> &[u8; ENCRYPTED_FIXED_FORMAT_PAYLOAD_LEN] {
        &self.payload
    }

    /// Parses the 6-byte payload into its PSM and Service ID components
    pub fn parse_payload(&self) -> Result<ParsedFixedFormatPayload, AdvDeserializationError> {
        let mut psm_bytes = [0u8; 2];
        psm_bytes.copy_from_slice(&self.payload[0..2]);
        let psm = u16::from_le_bytes(psm_bytes);

        let mut sid1_bytes = [0u8; 2];
        sid1_bytes.copy_from_slice(&self.payload[2..4]);
        let sid1 = u16::from_le_bytes(sid1_bytes);

        let mut sid2_bytes = [0u8; 2];
        sid2_bytes.copy_from_slice(&self.payload[4..6]);
        let sid2 = u16::from_le_bytes(sid2_bytes);

        let mut service_ids = ArrayVec::new();
        if sid1 != EMPTY_SERVICE_ID {
            let _ = service_ids.try_push(sid1);
        }
        if sid2 != EMPTY_SERVICE_ID {
            let _ = service_ids.try_push(sid2);
        }

        if service_ids.is_empty() {
            return Err(AdvDeserializationError::ParseError {
                details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
            });
        }

        Ok(ParsedFixedFormatPayload { psm, service_ids })
    }
}

impl HasIdentityMatch for FixedDecryptedAdv {
    type Version = crate::credential::fixed::Fixed;
    fn identity_token(&self) -> ldt_np_adv::V0IdentityToken {
        self.identity_token
    }
}

pub(crate) fn deser_decrypt_fixed_format<'adv, 'cred, C, Buf, P>(
    _arena: DeserializationArena<'adv, Buf>,
    cred_book: &'cred C,
    remaining: &'adv [u8],
    format_type: FixedFormatType,
) -> Result<EncryptedFixedFormatContents<C::Matched>, AdvDeserializationError>
where
    C: CredentialBook<'cred>,
    Buf: AdvBuffer,
    P: CryptoProvider,
{
    // The fixed format has: 1-byte hint, 2-byte short salt, 14-byte of encrypted identity token,
    // and 6 bytes of encrypted payload.
    // Total remaining length after header must be exactly 23 bytes.
    if remaining.len() != ENCRYPTED_FIXED_FORMAT_ADV_LEN {
        return Err(AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
        });
    }

    let identity_hint = remaining[0];
    if identity_hint != 0 {
        return Err(AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
        });
    }

    let short_salt_bytes: [u8; 2] =
        remaining[1..3].try_into().expect("Length checked to be exactly 23 above");

    let v0_salt = ldt_np_adv::V0Salt::from(short_salt_bytes);
    let salt_padder = ldt_np_adv::salt_padder::<P>(v0_salt);

    let actual_ciphertext = &remaining[3..];

    use crate::credential::fixed::FixedDiscoveryCryptoMaterial;
    for (crypto_material, match_data) in cred_book.fixed_iter() {
        let ldt = crypto_material.ldt_adv_cipher::<P>();
        if let Ok((v0_identity_token, plaintext)) =
            ldt.decrypt_and_verify(actual_ciphertext, &salt_padder)
        {
            let mut padded_ciphertext = [0xFFu8; 6];
            padded_ciphertext[..plaintext.len()].copy_from_slice(plaintext.as_slice());

            let decrypted_section = FixedDecryptedAdv {
                identity_token: v0_identity_token,
                salt: v0_salt,
                payload: padded_ciphertext,
            };

            use crate::credential::DiscoveryMetadataCryptoMaterial;
            return Ok(EncryptedFixedFormatContents {
                format_type,
                matched_credential: crate::credential::matched::WithMatchedCredential::new(
                    match_data.clone(),
                    crypto_material.metadata_nonce::<P>(),
                    decrypted_section,
                ),
            });
        }
    }

    Err(AdvDeserializationError::ParseError {
        details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
    })
}

/// Remaining payload length of an unencrypted fixed format advertisement (24 total - 1 byte version header).
pub const UNENCRYPTED_FIXED_FORMAT_REMAINING_LEN: usize = 23;

/// Fully-parsed contents from an unencrypted fixed format advertisement.
#[derive(Debug, PartialEq, Eq)]
pub struct UnencryptedFixedFormatContents<'adv> {
    format_type: FixedFormatType,
    psm: u16,
    session_id: [u8; 4],
    service_id: u16,
    device_type: crate::shared_data::DeviceType,
    is_name_truncated: bool,
    device_name: &'adv str,
}

impl<'adv> UnencryptedFixedFormatContents<'adv> {
    /// Returns the format type.
    pub fn format_type(&self) -> FixedFormatType {
        self.format_type
    }

    /// Returns the L2CAP PSM value. 0 means not present.
    pub fn psm(&self) -> u16 {
        self.psm
    }

    /// Returns the broadcast session ID.
    pub fn session_id(&self) -> [u8; 4] {
        self.session_id
    }

    /// Returns the service ID. 0xFFFF indicates an OnLost advertisement.
    pub fn service_id(&self) -> u16 {
        self.service_id
    }

    /// Returns the device form factor type.
    pub fn device_type(&self) -> crate::shared_data::DeviceType {
        self.device_type
    }

    /// Returns whether the device name was truncated.
    pub fn is_name_truncated(&self) -> bool {
        self.is_name_truncated
    }

    /// Returns the device name.
    pub fn device_name(&self) -> &'adv str {
        self.device_name
    }

    /// Returns whether this is an OnLost advertisement.
    pub fn is_on_lost(&self) -> bool {
        self.service_id == EMPTY_SERVICE_ID
    }
}

pub(crate) fn deser_unencrypted_fixed_format<'adv, Buf: AdvBuffer>(
    _arena: DeserializationArena<'adv, Buf>,
    remaining: &'adv [u8],
    format_type: FixedFormatType,
) -> Result<UnencryptedFixedFormatContents<'adv>, AdvDeserializationError> {
    // Unencrypted Fixed Format payload after the 1-byte header must be exactly 23 bytes
    if remaining.len() != UNENCRYPTED_FIXED_FORMAT_REMAINING_LEN {
        return Err(AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
        });
    }

    // Bytes 0-1: L2CAP PSM (u16 LE)
    let psm = u16::from_le_bytes(remaining[0..2].try_into().expect("Length checked to be 23"));
    // Bytes 2-5: Broadcast Session ID ([u8; 4])
    let session_id: [u8; 4] = remaining[2..6].try_into().expect("Length checked to be 23");
    // Bytes 6-7: Service ID (u16 LE, 0xFFFF indicates OnLost)
    let service_id =
        u16::from_le_bytes(remaining[6..8].try_into().expect("Length checked to be 23"));

    // Byte 8: Device Information Header (bits 4-7: device form factor, bit 0: truncation flag)
    let dev_info_header = remaining[8];
    let device_type = crate::shared_data::DeviceType::try_from(dev_info_header >> 4)
        .unwrap_or(crate::shared_data::DeviceType::Unknown);
    let is_name_truncated = (dev_info_header & 0x01) != 0;

    // Bytes 9-22: 14-byte raw device name field (zero-padded on right)
    let raw_name = &remaining[9..23];
    // Strip trailing zero padding (0x00) per protocol spec Section 2.1.8.3
    let mut end = raw_name.len();
    while end > 0 && raw_name[end - 1] == 0 {
        end -= 1;
    }
    let trimmed_name = &raw_name[..end];
    let device_name =
        core::str::from_utf8(trimmed_name).map_err(|_| AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
        })?;

    Ok(UnencryptedFixedFormatContents {
        format_type,
        psm,
        session_id,
        service_id,
        device_type,
        is_name_truncated,
        device_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_data::DeviceType;
    use crate::v0::serialize::fixed_format::UnencryptedFixFormatAdvBuilder;

    #[test]
    fn test_unencrypted_fixed_format_deserialize_normal() {
        let session_id = [1, 2, 3, 4];
        let builder = UnencryptedFixFormatAdvBuilder::new(
            0x1234,
            session_id,
            0x5678,
            DeviceType::Phone,
            "test_dev",
        );
        let adv = builder.into_advertisement();

        let mut buf = crate::buffer::StackBuffer::<100>::new();
        let contents = deser_unencrypted_fixed_format(
            crate::DeserializationArena::new(&mut buf),
            &adv[1..],
            FixedFormatType::Unencrypted,
        )
        .expect("should deserialize successfully");

        assert_eq!(contents.psm(), 0x1234);
        assert_eq!(contents.session_id(), [1, 2, 3, 4]);
        assert_eq!(contents.service_id(), 0x5678);
        assert_eq!(contents.device_type(), DeviceType::Phone);
        assert!(!contents.is_name_truncated());
        assert_eq!(contents.device_name(), "test_dev");
        assert!(!contents.is_on_lost());
    }

    #[test]
    fn test_unencrypted_fixed_format_deserialize_on_lost() {
        let session_id = [10, 20, 30, 40];
        let builder = UnencryptedFixFormatAdvBuilder::new_on_lost(session_id);
        let adv = builder.into_advertisement();

        let mut buf = crate::buffer::StackBuffer::<100>::new();
        let contents = deser_unencrypted_fixed_format(
            crate::DeserializationArena::new(&mut buf),
            &adv[1..],
            FixedFormatType::Unencrypted,
        )
        .expect("should deserialize OnLost successfully");

        assert_eq!(contents.session_id(), [10, 20, 30, 40]);
        assert_eq!(contents.service_id(), EMPTY_SERVICE_ID);
        assert!(contents.is_on_lost());
    }

    #[test]
    fn test_unencrypted_fixed_format_deserialize_invalid_len() {
        let bad_payload = [0u8; 22]; // Must be 23 bytes
        let mut buf = crate::buffer::StackBuffer::<100>::new();
        let res = deser_unencrypted_fixed_format(
            crate::DeserializationArena::new(&mut buf),
            &bad_payload,
            FixedFormatType::Unencrypted,
        );
        assert!(res.is_err());
    }
}
