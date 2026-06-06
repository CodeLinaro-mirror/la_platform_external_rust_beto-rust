// Copyright 2024 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the \"License\");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an \"AS IS\" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::extended::de_type::{DeType, HasDEType};
use crate::extended::deserialize::data_element::DeserializedDataElement;
use crate::extended::salt::{DeSalt, Unsalted};
use crate::extended::serialize::WriteDataElement;

use sink::Sink;
use thiserror::Error;
use tinyvec::ArrayVec;

/// Maximum length of a Service ID in bytes.
pub const MAX_SERVICE_ID_LEN: usize = 16;

/// Maximum length of Service-Specific Information (SSI) in bytes.
pub const MAX_SSI_LEN: usize = 32;

/// The maximum Service ID value that can be represented in the Supported Services bitmask.
pub const MAX_SUPPORTED_SERVICE_ID: u8 = 63;

/// The length of the Supported Services bitmask covering IDs 0-63.
pub const SUPPORTED_SERVICES_BITMASK_LEN: usize = (MAX_SUPPORTED_SERVICE_ID as usize + 1) / 8;

/// A Service Identifier.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct ServiceId(pub u128);

/// Errors that can occur when creating a ServiceId.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ServiceIdError {
    /// The Service ID byte slice is too long.
    #[error("The Service ID byte slice is too long.")]
    TooLong,
    /// The Service ID byte slice is empty.
    #[error("The Service ID byte slice is empty.")]
    Empty,
    /// The Service ID is not in the supported services range of 0-63.
    #[error("The Service ID is not in the supported services range of 0-63.")]
    NotInSupportedRange,
}

impl ServiceId {
    /// Checks if the Service ID is within the supported range (0-63).
    ///
    /// Returns the ID as a `u8` if valid.
    pub fn as_u8_if_in_supported_range(&self) -> Result<u8, ServiceIdError> {
        if self.0 <= MAX_SUPPORTED_SERVICE_ID as u128 {
            Ok(self.0 as u8)
        } else {
            Err(ServiceIdError::NotInSupportedRange)
        }
    }
}

impl From<u8> for ServiceId {
    fn from(byte: u8) -> Self {
        Self(byte as u128)
    }
}

impl From<u16> for ServiceId {
    fn from(val: u16) -> Self {
        Self(val as u128)
    }
}

impl From<u32> for ServiceId {
    fn from(val: u32) -> Self {
        Self(val as u128)
    }
}

impl From<u128> for ServiceId {
    fn from(val: u128) -> Self {
        Self(val)
    }
}

/// Supported Services Data Element (Type 0x06).
///
/// This DE is a bitmask indicating whether service IDs 0-63 are enabled.
/// The byte-order is little endian and the bit order is high-to-low.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportedServicesDataElement {
    /// The bitmask bytes.
    /// Service ID 0 -> Byte 0, Bit 7 (0b10000000)
    /// Service ID 1 -> Byte 0, Bit 6
    /// ...
    /// Service ID 7 -> Byte 0, Bit 0
    /// Service ID 8 -> Byte 1, Bit 7
    bitmask: ArrayVec<[u8; SUPPORTED_SERVICES_BITMASK_LEN]>,
}

impl SupportedServicesDataElement {
    /// Create a new SupportedServicesDataElement from a list of Service IDs.
    ///
    /// Service IDs outside the 0-63 range are ignored.
    pub fn try_from_service_ids(service_ids: &[ServiceId]) -> Result<Self, ServiceIdError> {
        if service_ids.is_empty() {
            // An empty set of services is represented by a single byte of 0.
            return Ok(Self {
                bitmask: tinyvec::array_vec!([u8; SUPPORTED_SERVICES_BITMASK_LEN] => 0),
            });
        }

        let mut bitmask_buf = [0u8; SUPPORTED_SERVICES_BITMASK_LEN];
        let mut highest_byte_idx = 0;

        for service_id in service_ids {
            let id = service_id.as_u8_if_in_supported_range()?;
            let byte_index = (id / 8) as usize;
            let bit_index = 7 - (id % 8);
            bitmask_buf[byte_index] |= 1 << bit_index;
            highest_byte_idx = highest_byte_idx.max(byte_index);
        }

        let mut bitmask = ArrayVec::new();
        // This unwrap is safe because `highest_byte_idx` will always be less than 8.
        bitmask
            .try_extend_from_slice(&bitmask_buf[..=highest_byte_idx])
            .expect("Capacity is sufficient (<= 8)");

        Ok(Self { bitmask })
    }

    /// Set a service ID (0-63) as enabled.
    pub fn set_service_enabled(&mut self, id: u8) {
        if id > MAX_SUPPORTED_SERVICE_ID {
            return;
        }
        let byte_index = (id / 8) as usize;
        let bit_index = 7 - (id % 8); // High-to-low

        // Extend bitmask if needed
        while self.bitmask.len() <= byte_index {
            self.bitmask.push(0);
        }

        self.bitmask[byte_index] |= 1 << bit_index;
    }

    /// Check if a service ID (0-63) is enabled.
    pub fn is_service_enabled(&self, id: u8) -> bool {
        if id > MAX_SUPPORTED_SERVICE_ID {
            return false;
        }
        let byte_index = (id / 8) as usize;
        let bit_index = 7 - (id % 8);

        if byte_index >= self.bitmask.len() {
            return false;
        }
        (self.bitmask[byte_index] & (1 << bit_index)) != 0
    }

    /// Get all enabled service IDs from this DE.
    pub fn service_ids(&self) -> impl Iterator<Item = ServiceId> + '_ {
        self.bitmask.iter().enumerate().flat_map(|(byte_index, &byte)| {
            (0..8).filter_map(move |bit_index| {
                if (byte & (1 << bit_index)) != 0 {
                    let id_val = (byte_index * 8 + (7 - bit_index)) as u8;
                    Some(ServiceId::from(id_val as u128))
                } else {
                    None
                }
            })
        })
    }
}

impl HasDEType for SupportedServicesDataElement {
    const DE_TYPE: DeType = DeType::const_from(0x06);
}

impl WriteDataElement for SupportedServicesDataElement {
    type Salt = Unsalted;
    fn write_de_contents<S: Sink<u8>>(&self, _salt: Self::Salt, sink: &mut S) -> Option<()> {
        sink.try_extend_from_slice(&self.bitmask)
    }
}

/// Errors raised when attempting to deserialize a Supported Services DE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportedServicesDeserializationError {
    /// The DE length was 0 or > 8.
    InvalidLength,
}

impl<'adv> DeserializedDataElement<'adv> for SupportedServicesDataElement {
    type DeserializationError = SupportedServicesDeserializationError;
    fn try_deserialize(
        _maybe_salt: Option<&DeSalt>,
        contents: &'adv [u8],
    ) -> Result<Self, Self::DeserializationError> {
        if contents.is_empty() || contents.len() > SUPPORTED_SERVICES_BITMASK_LEN {
            return Err(SupportedServicesDeserializationError::InvalidLength);
        }
        let mut bitmask = ArrayVec::new();
        let _ = bitmask.try_extend_from_slice(contents); // Should always work since len <= 8
        Ok(Self { bitmask })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_service_id_from_byte() {
        let id = ServiceId::from(10_u128);
        assert_eq!(id.0, 10);
        assert_eq!(id.as_u8_if_in_supported_range(), Ok(10));
    }

    #[test]
    fn test_supported_services_encoding() {
        // ID 0 -> Byte 0, Bit 7 (0x80)
        let de = SupportedServicesDataElement::try_from_service_ids(&[ServiceId::from(0_u128)])
            .expect("Should create DE");
        assert_eq!(de.bitmask.as_slice(), &[0x80]);

        // ID 1 -> Byte 0, Bit 6 (0x40)
        let de = SupportedServicesDataElement::try_from_service_ids(&[ServiceId::from(1_u128)])
            .expect("Should create DE");
        assert_eq!(de.bitmask.as_slice(), &[0x40]);

        // ID 7 -> Byte 0, Bit 0 (0x01)
        let de = SupportedServicesDataElement::try_from_service_ids(&[ServiceId::from(7_u128)])
            .expect("Should create DE");
        assert_eq!(de.bitmask.as_slice(), &[0x01]);

        // ID 8 -> Byte 1, Bit 7 (0x80)
        let de = SupportedServicesDataElement::try_from_service_ids(&[ServiceId::from(8_u128)])
            .expect("Should create DE");
        assert_eq!(de.bitmask.as_slice(), &[0x00, 0x80]);

        // Mixed
        let de = SupportedServicesDataElement::try_from_service_ids(&[
            ServiceId::from(0_u128),
            ServiceId::from(8_u128),
        ])
        .expect("Should create DE");
        assert_eq!(de.bitmask.as_slice(), &[0x80, 0x80]);
    }

    #[test]
    fn test_supported_services_decoding() {
        let bytes = &[0x80, 0x80];
        let de =
            SupportedServicesDataElement::try_deserialize(None, bytes).expect("Should deserialize");
        let mut ids = de.service_ids();

        // IDs are returned in increasing order of bit position (0 to 7) for each byte
        // Byte 0: 0x80 (bit 7) -> ID 0
        // Byte 1: 0x80 (bit 7) -> ID 8
        assert_eq!(ids.next(), Some(ServiceId::from(0_u128)));
        assert_eq!(ids.next(), Some(ServiceId::from(8_u128)));
        assert_eq!(ids.next(), None);
    }

    #[test]
    fn test_service_information_roundtrip() {
        let mut original = ServiceInformationDataElement::new();
        let ssi1 = [0xAA, 0xBB];
        let ssi2 = [];
        original.add_service(ServiceId::from(1_u128), &ssi1).expect("Should add service 1");
        original.add_service(ServiceId::from(2_u128), &ssi2).expect("Should add service 2");

        let mut buffer = ArrayVec::<[u8; 127]>::new();
        original.write_de_contents(Unsalted, &mut buffer).expect("Should write DE contents");

        let deserialized = DeserializedServiceInformationDE::try_deserialize(None, &buffer)
            .expect("Should deserialize");

        let mut iter = deserialized.iter();

        let (id, ssi) =
            iter.next().expect("Should have first service").expect("Should parse first service");
        assert_eq!(id, ServiceId::from(1_u128));
        assert_eq!(ssi, &[0xAA, 0xBB]);

        let (id, ssi) =
            iter.next().expect("Should have second service").expect("Should parse second service");
        assert_eq!(id, ServiceId::from(2_u128));
        let expected_ssi: &[u8] = &[];
        assert_eq!(ssi, expected_ssi);

        assert!(iter.next().is_none());
    }
}

/// Service Information pair (ID, SSI).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ServiceInfo<'a> {
    /// The Service Identifier.
    pub id: ServiceId,
    /// The Service-Specific Information.
    pub ssi: &'a [u8],
}

/// Service Information Data Element (Type 0x0A).
///
/// Contains a list of services and their Service-Specific Information (SSI).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ServiceInformationDataElement<'a> {
    services: ArrayVec<[ServiceInfo<'a>; 8]>, // Limit to 8 services to minimize stack usage.
}

/// Errors that can occur when adding a service to [ServiceInformationDataElement].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddServiceError {
    /// The maximum number of services has been reached.
    MaxServicesReached,
    /// The Service-Specific Information (SSI) is too long.
    SsiTooLong,
    /// A service with this ID has already been added.
    DuplicateId,
}

impl<'a> ServiceInformationDataElement<'a> {
    /// Create a new empty ServiceInformationDataElement.
    pub fn new() -> Self {
        Self { services: ArrayVec::new() }
    }

    /// Adds a service and its SSI to the DE.
    /// Returns Err if the list is full or SSI is too large.
    pub fn add_service(&mut self, id: ServiceId, ssi: &'a [u8]) -> Result<(), AddServiceError> {
        if self.services.len() == self.services.capacity() {
            return Err(AddServiceError::MaxServicesReached);
        }
        if ssi.len() > MAX_SSI_LEN {
            return Err(AddServiceError::SsiTooLong);
        }

        // Insert sorted by ID
        let pos = match self.services.binary_search_by(|info| info.id.cmp(&id)) {
            Ok(_) => return Err(AddServiceError::DuplicateId),
            Err(pos) => pos,
        };
        self.services.insert(pos, ServiceInfo { id, ssi });
        Ok(())
    }
}

impl HasDEType for ServiceInformationDataElement<'_> {
    const DE_TYPE: DeType = DeType::const_from(0x05);
}

impl WriteDataElement for ServiceInformationDataElement<'_> {
    type Salt = Unsalted;
    fn write_de_contents<S: Sink<u8>>(&self, _salt: Self::Salt, sink: &mut S) -> Option<()> {
        use crate::helpers::write_vlq_msb_u128;
        for service in &self.services {
            // Service ID (VLQ)
            let _ = write_vlq_msb_u128(service.id.0, sink)?;

            // SSI LEN (VLQ)
            let ssi_bytes = service.ssi;
            let _ = write_vlq_msb_u128(ssi_bytes.len() as u128, sink)?;
            sink.try_extend_from_slice(ssi_bytes)?; // SSI
        }
        Some(())
    }
}

/// Errors that can occur during deserialization of [ServiceInformationDataElement].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceInformationDeserializationError {
    /// The data is malformed (e.g. invalid VLQ).
    Malformed,
    /// The data is truncated.
    Truncated,
    /// Parsing the service ID failed.
    InvalidServiceId,
}

/// Deserialized version of Service Information DE.
/// Holds reference to the raw bytes and iterates on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeserializedServiceInformationDE<'adv> {
    contents: &'adv [u8],
}

impl<'adv> DeserializedServiceInformationDE<'adv> {
    /// Returns an iterator over the service information items.
    pub fn iter(&self) -> ServiceInfoIterator<'adv> {
        ServiceInfoIterator { contents: self.contents }
    }
}

impl HasDEType for DeserializedServiceInformationDE<'_> {
    const DE_TYPE: DeType = DeType::const_from(0x05);
}

impl<'adv> DeserializedDataElement<'adv> for DeserializedServiceInformationDE<'adv> {
    type DeserializationError = ServiceInformationDeserializationError;
    fn try_deserialize(
        _maybe_salt: Option<&DeSalt>,
        contents: &'adv [u8],
    ) -> Result<Self, Self::DeserializationError> {
        // Validate structure during deserialization.
        let mut rem = contents;
        while !rem.is_empty() {
            use crate::helpers::parse_vlq_msb_u128;
            // Service ID (VLQ)
            let (r, _id) = parse_vlq_msb_u128(rem)
                .map_err(|_| ServiceInformationDeserializationError::Malformed)?;
            rem = r;

            // SSI LEN (VLQ)
            let (r, ssi_len) = parse_vlq_msb_u128(rem)
                .map_err(|_| ServiceInformationDeserializationError::Malformed)?;
            let ssi_len = ssi_len as usize;
            rem = r;

            if ssi_len > MAX_SSI_LEN {
                return Err(ServiceInformationDeserializationError::Malformed);
            }

            if rem.len() < ssi_len {
                return Err(ServiceInformationDeserializationError::Truncated);
            }
            let (_ssi, r) = rem.split_at(ssi_len);
            rem = r;
        }
        Ok(Self { contents })
    }
}

/// Iterator over Service Info items (ID, SSI pairs).
pub struct ServiceInfoIterator<'a> {
    contents: &'a [u8],
}

impl<'a> Iterator for ServiceInfoIterator<'a> {
    type Item = Result<(ServiceId, &'a [u8]), ServiceInformationDeserializationError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.contents.is_empty() {
            return None;
        }

        use crate::helpers::parse_vlq_msb_u128;
        // Service ID (VLQ)
        let (rem, id) = match parse_vlq_msb_u128(self.contents) {
            Ok(v) => v,
            Err(_) => {
                self.contents = &[]; // Stop iteration
                return Some(Err(ServiceInformationDeserializationError::Malformed));
            }
        };

        // SSI LEN (VLQ)
        let (rem, ssi_len) = match parse_vlq_msb_u128(rem) {
            Ok(v) => v,
            Err(_) => {
                self.contents = &[];
                return Some(Err(ServiceInformationDeserializationError::Malformed));
            }
        };
        let ssi_len = ssi_len as usize;

        if ssi_len > MAX_SSI_LEN {
            self.contents = &[];
            return Some(Err(ServiceInformationDeserializationError::Malformed));
        }

        if rem.len() < ssi_len {
            self.contents = &[];
            return Some(Err(ServiceInformationDeserializationError::Truncated));
        }
        let (ssi, rem) = rem.split_at(ssi_len);

        self.contents = rem;
        Some(Ok((ServiceId(id), ssi)))
    }
}
