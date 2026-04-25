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

//! Checking of parsed NP advertisements for validity [e.g: Data Elements
//! are all valid for the advertisement version], with human-readable
//! and informative error messages for invalid advertisements.

use crate::context::*;
use crate::errors::*;
use crate::parser::*;
use std::ops::RangeInclusive;

/// An advertisement which contains no structural or
/// syntactic errors.
#[derive(Debug)]
pub struct CheckedAdvertisement {
    advertisement: Advertisement,
}

impl CheckedAdvertisement {
    pub fn advertisement(&self) -> &Advertisement {
        &self.advertisement
    }
}

impl From<CheckedAdvertisement> for Advertisement {
    fn from(checked_advertisement: CheckedAdvertisement) -> Advertisement {
        checked_advertisement.advertisement
    }
}

/// Checks for syntactic and structural errors in the passed
/// advertisement, calling `upon_success` for the case where
/// the advertisement is valid, and `upon_failure` for when
/// the advertisement is invalid.
pub fn check_advertisement<F, G, R>(
    advertisement: Advertisement,
    upon_success: F,
    upon_failure: G,
) -> R
where
    F: FnOnce(CheckedAdvertisement) -> R,
    G: FnOnce(&Advertisement, Vec<CheckerError>) -> R,
{
    let errors = find_pre_serialization_errors(&advertisement);
    if errors.is_empty() {
        let checked_advertisement = CheckedAdvertisement { advertisement };
        upon_success(checked_advertisement)
    } else {
        upon_failure(&advertisement, errors)
    }
}

/// Returns an ordered list of all errors (if any) which are present
/// in the given advertisement, and are detectable prior to any attempt
/// to serialize the advertisement as a bit-string.
/// The ordering of the errors should match the ordering of the elements
/// in the YAML-serialized version of the advertisement.
fn find_pre_serialization_errors(advertisement: &Advertisement) -> Vec<CheckerError> {
    let mut result = Vec::new();
    match advertisement {
        Advertisement::V0 { salt, encoding, data_elements } => {
            result.extend(find_salt_errors(AdvertisementVersion::V0, salt));
            result.extend(find_identity_errors(AdvertisementVersion::V0, encoding));

            let section_context =
                SectionContext { advertisement_version: AdvertisementVersion::V0, encoding };
            result.extend(find_data_elements_errors(section_context, data_elements));
        }
        Advertisement::V1 { sections } => {
            for section in sections {
                result.extend(find_identity_errors(AdvertisementVersion::V1, &section.encoding));

                result.extend(find_salt_errors(AdvertisementVersion::V1, &section.salt));

                let section_context = SectionContext {
                    advertisement_version: AdvertisementVersion::V1,
                    encoding: &section.encoding,
                };
                result.extend(find_data_elements_errors(section_context, &section.data_elements));
            }
        }
    }
    result
}

/// Finds errors [if any] with the given parsed salt for the given advertisement version
fn find_salt_errors(
    advertisement_version: AdvertisementVersion,
    maybe_salt: &Option<Salt>,
) -> impl Iterator<Item = CheckerError> {
    maybe_salt
        .as_ref()
        .and_then(|salt| match salt {
            Salt::Random => None,
            Salt::Specific(salt) => {
                if advertisement_version.get_num_salt_bytes() != salt.len() {
                    Some(WrongAmountOfSaltError { advertisement_version, salt })
                } else {
                    None
                }
            }
        })
        .map(CheckerError::from)
        .into_iter()
}

/// Finds errors [if any] with the given parsed identity for the given advertisement version
fn find_identity_errors(
    advertisement_version: AdvertisementVersion,
    encoding: &Encoding,
) -> impl Iterator<Item = CheckerError> {
    encoding
        .get_user_credential()
        .and_then(|user_credential| {
            find_user_credential_errors(advertisement_version, user_credential)
        })
        .into_iter()
}

/// Finds structural or syntactic errors [if any] with the given user credential
/// for the given advertisement version. This will not do any inspection of the
/// specified credential beyond verifying that it's correctly formatted.
fn find_user_credential_errors(
    advertisement_version: AdvertisementVersion,
    user_credential: &UserCredential,
) -> Option<CheckerError> {
    let maybe_identity_token = match user_credential {
        UserCredential::IdentityToken(identity_token) => Some(identity_token),
        _ => None,
    };
    maybe_identity_token
        .and_then(|identity_token| {
            if identity_token.len() != advertisement_version.get_num_identity_token_bytes() {
                Some(InvalidIdentityTokenSizeError { identity_token, advertisement_version })
            } else {
                None
            }
        })
        .map(CheckerError::from)
}

/// Finds errors [if any] with the given data elements for the given advertisement-section context
fn find_data_elements_errors<'a>(
    section_context: SectionContext<'a>,
    data_elements: &'a [DataElement],
) -> impl Iterator<Item = CheckerError<'a>> {
    data_elements.iter().flat_map(move |de| find_data_element_errors(section_context, de))
}

/// Finds errors [if any] with the given data element for the given advertisement-section context
fn find_data_element_errors<'a>(
    section_context: SectionContext<'a>,
    data_element: &'a DataElement,
) -> impl Iterator<Item = CheckerError<'a>> {
    let advertisement_version = section_context.advertisement_version;
    let identity = section_context.encoding;
    let advertisement_identity_kind = IdentityKind::from(identity);

    let data_element_kind = DataElementKind::from(data_element);

    let supported_versions = data_element_kind.get_supported_versions();
    let supported_identities = data_element_kind.get_supported_identities();

    let maybe_version_error = if supported_versions.contains(advertisement_version) {
        None
    } else {
        Some(DataElementWrongVersionError { advertisement_version, data_element })
    };

    let maybe_identity_error = if supported_identities.contains(advertisement_identity_kind) {
        None
    } else {
        // Shouldn't panic, since there are only two different identity kinds
        // (plaintext/ciphertext).
        let expected_kind = supported_identities.get_single_supported_identity().unwrap();
        Some(DataElementInvalidIdentityError { encoding: identity, data_element, expected_kind })
    };

    let specific_errors =
        validate_data_element_contents(advertisement_version, identity, data_element);

    maybe_version_error
        .into_iter()
        .map(CheckerError::from)
        .chain(maybe_identity_error.into_iter().map(CheckerError::from))
        .chain(specific_errors)
}

/// Performs data-element-specific validation, returning any errors encountered
/// while processing the contents of the passed data-element
fn validate_data_element_contents<'a>(
    advertisement_version: AdvertisementVersion,
    encoding: &'a Encoding,
    data_element: &'a DataElement,
) -> Vec<CheckerError<'a>> {
    let verify_size = |payload_size, expected_payload_size_range: RangeInclusive<usize>| {
        if expected_payload_size_range.contains(&payload_size) {
            Vec::new()
        } else {
            vec![CheckerError::from(WrongDataElementPayloadSizeError {
                advertisement_version,
                data_element,
                expected_payload_size_range,
            })]
        }
    };
    let verify_size_range = |payload_size, smallest_size, biggest_size| {
        verify_size(payload_size, smallest_size..=biggest_size)
    };

    match data_element {
        DataElement::TxPower(power) => {
            validate_tx_power(*power).into_iter().map(CheckerError::from).collect()
        }
        DataElement::Psm(_psm) => {
            // PSM value is always valid.
            Vec::new()
        }
        DataElement::DeviceInfo(device_info_de) => {
            validate_device_info(device_info_de).err().into_iter().map(CheckerError::from).collect()
        }
        DataElement::ContextSyncSeqNum(seq_num) => {
            validate_context_sync_seq_num(*seq_num).into_iter().map(CheckerError::from).collect()
        }
        DataElement::Actions(actions) => {
            let mut action_errors =
                validate_actions_de_contents(advertisement_version, encoding, actions);
            // For V1, each action gets its own separate byte, which is why
            // we need to check the total length there. For V0, they're bit indices,
            // and they're checked in `validate_actions_de_contents`
            if let AdvertisementVersion::V1 = advertisement_version {
                let mut size_errors = verify_size_range(actions.len(), 0, 127);
                action_errors.append(&mut size_errors);
            }
            action_errors
        }
        DataElement::ConnectivityInfo(connectivity_info) => {
            let mut errors = vec![];
            if let Some(ble_info) = connectivity_info.ble_info.as_ref() {
                if let Some(gatt_service_identifier) = ble_info.gatt_service_identifier.as_ref() {
                    errors.extend_from_slice(&verify_size_range(
                        gatt_service_identifier.len(),
                        0,
                        17,
                    ));
                }
            }
            if let Some(wifi_lan_info) = connectivity_info.wifi_lan_info.as_ref() {
                if let Some(ip) = wifi_lan_info.ip.as_ref() {
                    if ip.len() != 4 && ip.len() != 16 {
                        errors.extend_from_slice(&verify_size_range(ip.len(), 4, 16));
                    }
                }
            }
            errors
        }
        DataElement::Generic(generic) => {
            if generic.de_type == 0xFFFFFFFF {
                vec![ForbiddenDETypeCodeError.into()]
            } else {
                Vec::new()
            }
        }
    }
}

/// Verifies that the given transmission power level falls within [-100, 20].
/// Returns Empty if the value is valid, and otherwise a [`TxPowerOutOfRangeError`].
fn validate_tx_power(tx_power: i8) -> Option<TxPowerOutOfRangeError> {
    if (-100..=20).contains(&tx_power) {
        None
    } else {
        Some(TxPowerOutOfRangeError { tx_power })
    }
}

/// Verifies that the given device info has a device name within 5-9 bytes.
/// Returns Empty if the value is valid, and otherwise a [`DeviceNameWrongLengthError`].
fn validate_device_info(device_info_de: &DeviceInfoDE) -> Result<(), DeviceNameWrongLengthError> {
    if device_info_de.device_name.len() <= 9 && device_info_de.device_name.len() >= 5 {
        Ok(())
    } else {
        Err(DeviceNameWrongLengthError)
    }
}

/// Verifies that the given Context Sync sequence number fits within the
/// low nibble of a byte. Returns Empty if the value is valid, and otherwise
/// a [`ContextSyncSeqNumOutOfRangeError`].
fn validate_context_sync_seq_num(
    context_sync_seq_num: u8,
) -> Option<ContextSyncSeqNumOutOfRangeError> {
    if (0..=15).contains(&context_sync_seq_num) {
        None
    } else {
        Some(ContextSyncSeqNumOutOfRangeError { context_sync_seq_num })
    }
}

/// Verifies that the actions field only contains actions
/// which are acceptable for the given advertisement version.
fn validate_actions_de_contents<'a>(
    advertisement_version: AdvertisementVersion,
    encoding: &'a Encoding,
    actions: &'a [Action],
) -> Vec<CheckerError<'a>> {
    let identity_kind = IdentityKind::from(encoding);

    let mut result = Vec::new();
    for action in actions {
        if !action.get_supported_versions().contains(advertisement_version) {
            result.push(ActionWrongVersionError { advertisement_version, action }.into());
        }
        let supported_identities = action.get_supported_identities();
        if !supported_identities.contains(identity_kind) {
            // Won't panic, since there are only two identity kinds.
            let expected_kind = supported_identities.get_single_supported_identity().unwrap();
            result.push(ActionInvalidIdentityError { encoding, action, expected_kind }.into());
        }
    }
    result
}
