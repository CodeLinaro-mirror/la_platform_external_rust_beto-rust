// Copyright 2024 Google LLC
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

extern crate core;

#[cfg(test)]
mod tests;

use base64::prelude::*;
use crypto_provider::CryptoProvider;

pub type UtcDateTime = chrono::DateTime<chrono::Utc>;

/// A combined (V0+V1) broadcast credential augmented with Google-specific additional data.
#[derive(Clone)]
pub struct BroadcastCredential {
    pub vendor_agnostic: np_creds_interchange::BothBroadcastCredential,
    pub google_specific: CommonCredential,
}

impl BroadcastCredential {
    /// Derives the shared credential which may be used to discover advertisement
    /// contents broadcast using this credential.
    pub fn to_discovery_credential<C: CryptoProvider>(&self) -> DiscoveryCredential {
        DiscoveryCredential {
            vendor_agnostic: self.vendor_agnostic.derive_discovery_credential::<C>(),
            google_specific: self.google_specific.clone(),
        }
    }
}

/// A combined (V0+V1) discovery credential augmented with google-specific additional data.
#[derive(Clone)]
pub struct DiscoveryCredential {
    pub vendor_agnostic: np_creds_interchange::BothDiscoveryCredential,
    pub google_specific: CommonCredential,
}

#[derive(Debug, Eq, PartialEq, Copy, Clone)]
pub enum TrustType {
    Private,
    Trusted,
}

/// Errors that can occur when dealing with credentials
#[derive(Debug, PartialEq, Eq)]
pub enum CredentialError {
    /// Could not decrypt the credential metadata
    MetadataDecryptionError,
}

/// Interchange vendor-specific fields format name.
pub const VENDOR_FORMAT_NAME: &str = "google_np";

/// Interchange field name for the 32-byte "secret ID" used for correlating
/// devices across multiple broadcast media.
pub const SECRET_ID_FIELD_NAME: &str = "secretId";

/// Interchange field name for the encrypted credential metadata.
pub const ENCRYPTED_METADATA_FIELD_NAME: &str = "encryptedMetadata";

/// Interchange field name for the start of the time interval
/// in which the credential is valid.
pub const NOT_BEFORE_FIELD_NAME: &str = "notBefore";

/// Interchange field name for the end of the time interval
/// in which the credential is valid.
pub const NOT_AFTER_FIELD_NAME: &str = "notAfter";

/// The shared Google-specific fields across V0/V1 Broadcast/Discovery credentials
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct CommonCredential {
    pub secret_id: [u8; 32],
    pub encrypted_metadata: Vec<u8>,
    pub not_before: UtcDateTime,
    pub not_after: UtcDateTime,
}

fn string_value(text: String) -> ::protobuf::well_known_types::struct_::Value {
    let mut result = ::protobuf::well_known_types::struct_::Value::default();
    result.set_string_value(text);
    result
}

impl From<&CommonCredential> for np_creds_interchange::VendorInformation {
    fn from(cred_info: &CommonCredential) -> Self {
        let mut vendor_fields = ::protobuf::well_known_types::struct_::Struct::default();

        vendor_fields.fields.insert(
            SECRET_ID_FIELD_NAME.to_owned(),
            string_value(BASE64_STANDARD.encode(cred_info.secret_id)),
        );
        vendor_fields.fields.insert(
            ENCRYPTED_METADATA_FIELD_NAME.to_owned(),
            string_value(BASE64_STANDARD.encode(&cred_info.encrypted_metadata)),
        );
        vendor_fields.fields.insert(
            NOT_BEFORE_FIELD_NAME.to_owned(),
            string_value(cred_info.not_before.to_rfc3339()),
        );
        vendor_fields.fields.insert(
            NOT_AFTER_FIELD_NAME.to_owned(),
            string_value(cred_info.not_after.to_rfc3339()),
        );

        np_creds_interchange::VendorInformation {
            vendor_format_name: VENDOR_FORMAT_NAME.to_owned(),
            vendor_fields: Some(vendor_fields).into(),
            ..Default::default()
        }
    }
}

#[derive(Debug)]
pub enum InterchangeConversionError {
    /// Error raised when the expressed vendor format is not "google_np".
    WrongVendorFormat,
    /// Error raised when the vendor fields are not interpretable
    /// as Google-specific additional credential fields, possibly
    /// due to malformed data.
    InvalidData(&'static str),
}

fn try_get_string_value(value: &::protobuf::well_known_types::struct_::Value) -> Option<&str> {
    match value.has_string_value() {
        false => None,
        true => Some(value.string_value()),
    }
}

fn try_from_base64<T>(base64_value: &::protobuf::well_known_types::struct_::Value) -> Option<T>
where
    T: for<'a> TryFrom<&'a [u8]>,
{
    let base64_str = try_get_string_value(base64_value)?;
    let bytes = BASE64_STANDARD.decode(base64_str).ok()?;
    T::try_from(&bytes).ok()
}

impl TryFrom<np_creds_interchange::VendorInformation> for CommonCredential {
    type Error = InterchangeConversionError;
    fn try_from(vendor_info: np_creds_interchange::VendorInformation) -> Result<Self, Self::Error> {
        if vendor_info.vendor_format_name != VENDOR_FORMAT_NAME {
            return Err(InterchangeConversionError::WrongVendorFormat);
        }
        let vendor_fields = vendor_info.vendor_fields.into_option();
        let vendor_fields = vendor_fields.ok_or(InterchangeConversionError::InvalidData(
            "No vendor-specific information included",
        ))?;
        let vendor_fields = vendor_fields.fields;

        let secret_id = vendor_fields
            .get(SECRET_ID_FIELD_NAME)
            .and_then(try_from_base64)
            .ok_or(InterchangeConversionError::InvalidData("Invalid secret ID"))?;

        let encrypted_metadata = vendor_fields
            .get(ENCRYPTED_METADATA_FIELD_NAME)
            .and_then(try_from_base64)
            .ok_or(InterchangeConversionError::InvalidData("Invalid encrypted metadata"))?;

        let not_before = vendor_fields
            .get(NOT_BEFORE_FIELD_NAME)
            .and_then(try_get_string_value)
            .and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok())
            .ok_or(InterchangeConversionError::InvalidData("Invalid credential start time"))?;
        let not_before = not_before.into();

        let not_after = vendor_fields
            .get(NOT_AFTER_FIELD_NAME)
            .and_then(try_get_string_value)
            .and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok())
            .ok_or(InterchangeConversionError::InvalidData("Invalid credential end time"))?;
        let not_after = not_after.into();

        Ok(Self { secret_id, encrypted_metadata, not_before, not_after })
    }
}

/// Some Google-specific credential which is either a discovery or broadcast credential.
pub enum Credential {
    /// A Google-specific broadcast credential.
    Broadcast(BroadcastCredential),
    /// A Google-specific discovery credential.
    Discovery(DiscoveryCredential),
}

impl Credential {
    /// Attempts to coerce this Google-specific NP credential into a Google-specific broadcast credential.
    pub fn try_into_broadcast_cred(self) -> Option<BroadcastCredential> {
        match self {
            Self::Broadcast(x) => Some(x),
            _ => None,
        }
    }
    /// Attempts to coerce this Google-specific NP credential into a Google-specific discovery credential.
    pub fn try_into_discovery_cred(self) -> Option<DiscoveryCredential> {
        match self {
            Self::Discovery(x) => Some(x),
            _ => None,
        }
    }
}

impl From<Credential> for np_creds_interchange::Credential {
    fn from(cred: Credential) -> np_creds_interchange::Credential {
        match cred {
            Credential::Broadcast(cred) => {
                let vendor_info = (&cred.google_specific).into();
                np_creds_interchange::Credential {
                    data: np_creds_interchange::BroadcastCredential::Both(cred.vendor_agnostic)
                        .into(),
                    vendor_info,
                }
            }
            Credential::Discovery(cred) => {
                let vendor_info = (&cred.google_specific).into();
                np_creds_interchange::Credential {
                    data: np_creds_interchange::DiscoveryCredential::Both(cred.vendor_agnostic)
                        .into(),
                    vendor_info,
                }
            }
        }
    }
}

impl TryFrom<np_creds_interchange::Credential> for Credential {
    type Error = InterchangeConversionError;
    fn try_from(cred: np_creds_interchange::Credential) -> Result<Self, Self::Error> {
        let google_specific = cred.vendor_info.try_into()?;
        match cred.data {
            np_creds_interchange::CredentialVariant::BroadcastCred(
                np_creds_interchange::BroadcastCredential::Both(vendor_agnostic),
            ) => {
                Ok(Credential::Broadcast(BroadcastCredential { vendor_agnostic, google_specific }))
            }
            np_creds_interchange::CredentialVariant::DiscoveryCred(
                np_creds_interchange::DiscoveryCredential::Both(vendor_agnostic),
            ) => {
                Ok(Credential::Discovery(DiscoveryCredential { vendor_agnostic, google_specific }))
            }
            _ => Err(InterchangeConversionError::InvalidData(
                "Google credentials should always have V0+V1 data",
            )),
        }
    }
}
