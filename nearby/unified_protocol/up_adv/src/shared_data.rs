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

//! Data types shared between V0 and V1 advertisements

use sink::Sink;
use strum_macros::FromRepr;
use tinyvec::ArrayVec;

/// Power in dBm, calibrated as per
/// [Eddystone](https://github.com/google/eddystone/tree/master/eddystone-uid#tx-power)
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct TxPower {
    /// Power in `[-127, 20]`
    power: i8,
}

impl TxPower {
    /// Power in `[-127, 20]`
    pub fn as_i8(&self) -> i8 {
        self.power
    }
}

impl TryFrom<i8> for TxPower {
    type Error = TxPowerOutOfRange;

    fn try_from(value: i8) -> Result<Self, Self::Error> {
        if !(-127..=20).contains(&value) {
            Err(TxPowerOutOfRange)
        } else {
            Ok(TxPower { power: value })
        }
    }
}

/// Tx power was out of the valid range `[-127, 20]`.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("Tx power out of range")]
pub struct TxPowerOutOfRange;

/// MDP's context sync number, used to inform other devices that they have stale context.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct ContextSyncSeqNum {
    /// 4-bit sequence
    num: u8,
}

impl ContextSyncSeqNum {
    /// Returns the context seq num as a u8
    pub fn as_u8(&self) -> u8 {
        self.num
    }
}

impl TryFrom<u8> for ContextSyncSeqNum {
    type Error = ContextSyncSeqNumOutOfRange;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        // must only have low nibble
        if value > 0x0F {
            Err(ContextSyncSeqNumOutOfRange)
        } else {
            Ok(ContextSyncSeqNum { num: value })
        }
    }
}

/// Seq num must be in `[0-15]`.
#[derive(Debug, PartialEq, Eq)]
pub struct ContextSyncSeqNumOutOfRange;

/// The Operating system platform of a device.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, FromRepr, strum_macros::EnumIter, Default)]
pub enum DevicePlatform {
    /// The device platform is unknown.
    #[default]
    Unknown = 0,
    /// Android platform.
    Android = 1,
    /// iOS platform.
    Ios = 2,
    /// ChromeOS platform.
    ChromeOS = 3,
    /// Windows platform.
    Windows = 4,
}

impl TryFrom<u8> for DevicePlatform {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        DevicePlatform::from_repr(value).ok_or(())
    }
}

/// The minimum length of a device name in a `DeviceInfo` data element.
pub const MIN_DEVICE_NAME_LEN: usize = 5;
/// The maximum length of a device name in a `DeviceInfo` data element.
pub const MAX_DEVICE_NAME_LEN: usize = 9;

/// Device information including a device type and a device name.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct DeviceInfo {
    form_factor: FormFactor,
    name_truncated: bool,
    device_name: ArrayVec<[u8; MAX_DEVICE_NAME_LEN]>,
}

impl DeviceInfo {
    /// The device type.
    pub fn device_type(&self) -> FormFactor {
        self.form_factor
    }

    /// Whether or not the device name was truncated.
    pub fn name_truncated(&self) -> bool {
        self.name_truncated
    }

    /// The device name.
    pub fn device_name(&self) -> &[u8] {
        &self.device_name
    }
}

/// Errors that can occur when creating a `DeviceInfo`.
#[derive(Debug, PartialEq, Eq)]
pub enum DeviceInfoMalformed {
    /// The device name is too short.
    NameTooShort,
    /// The device name is too long.
    NameTooLong,
}

impl<'a> TryFrom<(FormFactor, bool, &'a [u8])> for DeviceInfo {
    type Error = DeviceInfoMalformed;

    fn try_from(
        (form_factor, name_truncated, device_name): (FormFactor, bool, &'a [u8]),
    ) -> Result<Self, Self::Error> {
        if device_name.len() < MIN_DEVICE_NAME_LEN {
            Err(DeviceInfoMalformed::NameTooShort)
        } else if device_name.len() > MAX_DEVICE_NAME_LEN {
            Err(DeviceInfoMalformed::NameTooLong)
        } else {
            let mut array_vec = ArrayVec::new();
            array_vec.try_extend_from_slice(device_name).ok_or(DeviceInfoMalformed::NameTooLong)?;
            Ok(Self { form_factor, name_truncated, device_name: array_vec })
        }
    }
}

/// The length in bytes of a [`DedupHint`].
pub const DEDUP_HINT_LENGTH: usize = 5;

/// Information to dedupe advertisements from the same device across different mediums.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DedupHint {
    hint_bytes: [u8; DEDUP_HINT_LENGTH],
}
impl From<[u8; DEDUP_HINT_LENGTH]> for DedupHint {
    fn from(hint_bytes: [u8; DEDUP_HINT_LENGTH]) -> Self {
        Self { hint_bytes }
    }
}
impl DedupHint {
    /// Gets the raw bytes of this dedup hint.
    pub fn as_bytes(&self) -> [u8; DEDUP_HINT_LENGTH] {
        self.hint_bytes
    }
}

/// Errors raised when attempting to deserialize a dedup hint DE
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeduplicationHintMalformed {
    /// The size of the payload in bytes didn't match `DEDUP_HINT_LENGTH`.
    WrongLength,
}

/// A characteristic identifying a capability of a device.
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy, Hash)]
#[repr(u8)]
pub enum DeviceCapability {
    /// The device has internet connectivity.
    #[default]
    InternetConnectivity = 0,
    /// The device is a cast receiver.
    CastReceiver = 1,
    /// The device is a camera.
    Camera = 2,
    /// The device is a speaker.
    Speaker = 3,
}

/// A generic data element for capabilities and requirements.
/// The T type parameter will be either `Capabilities` or `Requirements`.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilityBitset(pub u8);

impl From<CapabilityBitset> for u8 {
    fn from(bitset: CapabilityBitset) -> Self {
        bitset.0
    }
}

impl TryFrom<u8> for CapabilityBitset {
    type Error = CapabilityBitsetDeserializationError;

    fn try_from(byte: u8) -> Result<Self, Self::Error> {
        // Check for reserved bits. The 4 high bits are reserved.
        if byte & 0b1111_0000 != 0 {
            return Err(CapabilityBitsetDeserializationError::ReservedBitsSet);
        }
        Ok(Self(byte))
    }
}

impl CapabilityBitset {
    /// Creates a new empty capability bitset data element.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a capability to the bitset.
    pub fn add(&mut self, capability: DeviceCapability) {
        self.0 |= 1 << (capability as u8);
    }

    /// Checks if a capability is present in the bitset.
    pub fn has(&self, capability: DeviceCapability) -> bool {
        (self.0 >> (capability as u8)) & 1 == 1
    }

    /// Creates a `CapabilityBitSetDataElement<T>` from a list of capabilities.
    pub fn from_capabilities(capabilities: tinyvec::ArrayVec<[DeviceCapability; 4]>) -> Self {
        let mut caps = Self::new();
        for &capability in capabilities.iter() {
            caps.add(capability);
        }
        caps
    }
}

/// Errors that can occur when deserializing a capability bitset DE.
#[derive(Debug, PartialEq, Eq, Clone, Copy, thiserror::Error)]
pub enum CapabilityBitsetDeserializationError {
    /// The DE payload was not exactly 1 byte.
    #[error("Invalid length")]
    InvalidLength,
    /// Reserved bits in the byte were set.
    #[error("Reserved bits set")]
    ReservedBitsSet,
}

/// The type of discovery in a control frame.
#[repr(u8)]
#[derive(Debug, Eq, PartialEq, Hash, Clone, Copy, FromRepr)]
pub enum DiscoveryType {
    /// Discovers nearby devices on mDNS and BLE.
    Ambient,
    /// Discovers nearby devices over all mediums.
    Active,
}

impl TryFrom<u8> for DiscoveryType {
    type Error = DiscoveryTypeUnknown;

    // We implement try_from to maintain the standard Rust idiom for fallible conversions.
    // This is the expected API for any crate consuming DiscoveryType directly.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::from_repr(value).ok_or(DiscoveryTypeUnknown)
    }
}

/// The form factor of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, FromRepr, strum_macros::EnumIter)]
#[repr(u8)]
pub enum FormFactor {
    /// Unknown device type.
    #[default]
    Unknown = 0,
    /// A phone.
    Phone = 1,
    /// A tablet.
    Tablet = 2,
    /// A laptop computer.
    Laptop = 3,
    /// A desktop computer.
    Desktop = 4,
    /// A television.
    Tv = 5,
    /// A wearable watch.
    Watch = 6,
    /// An automotive system.
    Automotive = 7,
    /// An extended reality (XR) device.
    Xr = 8,
}

impl From<FormFactor> for u8 {
    fn from(value: FormFactor) -> Self {
        value as u8
    }
}

impl TryFrom<u8> for FormFactor {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Unknown),
            1 => Ok(Self::Phone),
            2 => Ok(Self::Tablet),
            3 => Ok(Self::Laptop),
            4 => Ok(Self::Desktop),
            5 => Ok(Self::Tv),
            6 => Ok(Self::Watch),
            7 => Ok(Self::Automotive),
            8 => Ok(Self::Xr),
            _ => Err(value),
        }
    }
}

/// Tx power was out of the valid range `[-127, 20]`.
#[derive(Debug, PartialEq, Eq)]
pub struct DiscoveryTypeUnknown;

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tx_power_out_of_range() {
        assert_eq!(TxPowerOutOfRange, TxPower::try_from(-128).unwrap_err());
        assert_eq!(TxPowerOutOfRange, TxPower::try_from(21).unwrap_err());
    }

    #[test]
    fn tx_power_ok() {
        assert_eq!(-127, TxPower::try_from(-127).unwrap().power);
        assert_eq!(20, TxPower::try_from(20).unwrap().power);
    }

    #[test]
    fn context_sync_seq_num_out_of_range() {
        assert_eq!(ContextSyncSeqNumOutOfRange, ContextSyncSeqNum::try_from(0x10).unwrap_err());
    }

    #[test]
    fn context_sync_seq_num_ok() {
        assert_eq!(0x0F, ContextSyncSeqNum::try_from(0x0F).unwrap().num);
    }

    #[test]
    fn device_info_name_too_short() {
        assert_eq!(
            DeviceInfoMalformed::NameTooShort,
            DeviceInfo::try_from((FormFactor::Phone, false, "abcd".as_bytes())).unwrap_err()
        );
    }

    #[test]
    fn device_info_name_too_long() {
        assert_eq!(
            DeviceInfoMalformed::NameTooLong,
            DeviceInfo::try_from((FormFactor::Phone, false, "0123456789".as_bytes())).unwrap_err()
        );
    }

    #[test]
    fn device_info_ok() {
        let device_info =
            DeviceInfo::try_from((FormFactor::Phone, true, "abcde".as_bytes())).unwrap();
        assert_eq!(device_info.device_type(), FormFactor::Phone);
        assert!(device_info.name_truncated());
        assert_eq!(device_info.device_name(), "abcde".as_bytes());
    }

    #[test]
    fn capability_bitset_from_byte() {
        let capability_bitset = CapabilityBitset::try_from(0b0000_1101).unwrap();
        assert!(capability_bitset.has(DeviceCapability::InternetConnectivity));
        assert!(!capability_bitset.has(DeviceCapability::CastReceiver));
        assert!(capability_bitset.has(DeviceCapability::Camera));
        assert!(capability_bitset.has(DeviceCapability::Speaker));
    }

    #[test]
    fn capability_bitset_reserved_bits_set() {
        let err = CapabilityBitset::try_from(0b0001_0001).unwrap_err();
        assert_eq!(err, CapabilityBitsetDeserializationError::ReservedBitsSet);
    }

    #[test]
    fn test_form_factor_conversions() {
        for i in 0..=8 {
            let ff = FormFactor::try_from(i);
            assert!(ff.is_ok());
            if let Ok(ff) = ff {
                assert_eq!(u8::from(ff), i);
            }
        }
        assert!(FormFactor::try_from(9).is_err());
    }
}
