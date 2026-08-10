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

//! UP version header (the first byte) support.
//!
//! The version header byte is 3 bits of version followed by 5 reserved bits.
//!
//! For V0 (`0b000`), the 5 bits are used for flags and fixed format type.

use nom::{bytes::complete as bytes_complete, combinator, number};

// 3-bit versions (high 3 bits in version header)
const PROTOCOL_VERSION_V0: u8 = 0;

/// Error type returned when parsing an unknown fixed format type from bits.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct UnknownFixedFormatType;

/// Types of BLE fixed formats.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FixedFormatType {
    /// No fixed format.
    NoFixedFormat = 0,
    /// Wake-up fixed format.
    WakeUp = 1,
    /// Encrypted fixed format.
    Encrypted = 2,
    /// Unencrypted fixed format.
    Unencrypted = 3,
}

impl TryFrom<u8> for FixedFormatType {
    type Error = UnknownFixedFormatType;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(FixedFormatType::NoFixedFormat),
            1 => Ok(FixedFormatType::WakeUp),
            2 => Ok(FixedFormatType::Encrypted),
            3 => Ok(FixedFormatType::Unencrypted),
            _ => Err(UnknownFixedFormatType),
        }
    }
}

/// Represents the parsed first byte of the broadcast.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum BroadcastVersion {
    /// Standard V0 protocol.
    V0 {
        /// True if it has fixed identity hash
        has_fixed_identity_hash: bool,
        /// True if it has root salt
        has_root_salt: bool,
        /// True if it is a wakeup advertisement
        is_wakeup: bool,
        /// The fixed format type if specified in the header
        fixed_format: FixedFormatType,
    },
    /// Unsupported protocol version
    Unsupported {
        /// The protocol version number
        version_number: u8,
        /// Version specific information
        version_specific: u8,
    },
}

impl BroadcastVersion {
    const VERSION_NUMBER_SHIFT: u8 = 5;
    const VERSION_SPECIFIC_MASK: u8 = 0x1F; // Lower 5 bits

    // V0 Flags (within the 5 version_specific bits)
    pub(crate) const FLAG_FIXED_IDENTITY_HASH: u8 = 0x10;
    pub(crate) const FLAG_ROOT_SALT: u8 = 0x08;
    pub(crate) const FLAG_WAKEUP: u8 = 0x04;
    pub(crate) const FLAG_FIXED_FORMAT_MASK: u8 = 0x03;

    /// Parses the version byte.
    pub fn from_byte(byte: u8) -> Self {
        let version_number = byte >> Self::VERSION_NUMBER_SHIFT;
        let version_specific = byte & Self::VERSION_SPECIFIC_MASK;

        match version_number {
            PROTOCOL_VERSION_V0 => {
                let fixed_format_bits = version_specific & Self::FLAG_FIXED_FORMAT_MASK;
                let fixed_format = match FixedFormatType::try_from(fixed_format_bits) {
                    Ok(f) => f,
                    Err(_) => {
                        return BroadcastVersion::Unsupported { version_number, version_specific }
                    }
                };
                BroadcastVersion::V0 {
                    has_fixed_identity_hash: (version_specific & Self::FLAG_FIXED_IDENTITY_HASH)
                        != 0,
                    has_root_salt: (version_specific & Self::FLAG_ROOT_SALT) != 0,
                    is_wakeup: (version_specific & Self::FLAG_WAKEUP) != 0,
                    fixed_format,
                }
            }
            _ => BroadcastVersion::Unsupported { version_number, version_specific },
        }
    }

    /// Encodes to a byte.
    pub fn to_byte(self) -> u8 {
        match self {
            BroadcastVersion::V0 {
                has_fixed_identity_hash,
                has_root_salt,
                is_wakeup,
                fixed_format,
            } => {
                let mut specific = 0u8;
                if has_fixed_identity_hash {
                    specific |= BroadcastVersion::FLAG_FIXED_IDENTITY_HASH;
                }
                if has_root_salt {
                    specific |= BroadcastVersion::FLAG_ROOT_SALT;
                }
                if is_wakeup {
                    specific |= BroadcastVersion::FLAG_WAKEUP;
                }
                if fixed_format != FixedFormatType::NoFixedFormat {
                    specific |= fixed_format as u8;
                }
                (PROTOCOL_VERSION_V0 << BroadcastVersion::VERSION_NUMBER_SHIFT) | specific
            }
            BroadcastVersion::Unsupported { version_number, version_specific } => {
                (version_number << BroadcastVersion::VERSION_NUMBER_SHIFT) | version_specific
            }
        }
    }
}

/// Version header byte for V0
pub const VERSION_HEADER_V0: u8 = PROTOCOL_VERSION_V0 << 5;
/// The length of a V0 fixed identity hash in bytes.
pub(crate) const V0_HEADER_HASH_LEN: usize = 3;
pub(crate) const V0_HEADER_SALT_LEN: usize = 16;
/// Prefix byte for V0 wakeup advertisements with Fixed Identity Hash.
pub const V0_WAKEUP_FIH_PREFIX: u8 = 0x14;

/// A parsed UP Version Header that indicates the V0 protocol is in use.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct V0AdvHeader {
    version: BroadcastVersion,
    fixed_identity_hash: Option<[u8; V0_HEADER_HASH_LEN]>,
    root_salt: Option<[u8; V0_HEADER_SALT_LEN]>,
    fixed_format: FixedFormatType,
}

impl V0AdvHeader {
    /// Parse a UP advertisement header.
    pub(crate) fn parse(adv: &[u8]) -> nom::IResult<&[u8], Self> {
        let (input, header_byte) = number::complete::u8(adv)?;
        let version = BroadcastVersion::from_byte(header_byte);

        match version {
            BroadcastVersion::V0 {
                has_fixed_identity_hash,
                has_root_salt,
                is_wakeup: _,
                fixed_format,
            } => {
                let (input, fixed_identity_hash) = combinator::cond(
                    has_fixed_identity_hash,
                    combinator::map(bytes_complete::take(V0_HEADER_HASH_LEN), |h: &[u8]| {
                        h.try_into().expect("slice length checked by take")
                    }),
                )(input)?;

                let (input, root_salt) = combinator::cond(
                    has_root_salt,
                    combinator::map(bytes_complete::take(V0_HEADER_SALT_LEN), |s: &[u8]| {
                        s.try_into().expect("slice length checked by take")
                    }),
                )(input)?;

                Ok((input, Self { version, fixed_identity_hash, root_salt, fixed_format }))
            }
            BroadcastVersion::Unsupported { .. } => combinator::fail(adv),
        }
    }

    /// The version header byte
    pub(crate) fn contents(&self) -> u8 {
        self.version.to_byte()
    }

    /// The fixed identity hash, if present.
    #[allow(dead_code)]
    pub fn fixed_identity_hash(&self) -> Option<[u8; V0_HEADER_HASH_LEN]> {
        self.fixed_identity_hash
    }

    /// The root salt, if present.
    #[allow(dead_code)]
    pub fn root_salt(&self) -> Option<[u8; V0_HEADER_SALT_LEN]> {
        self.root_salt
    }

    /// Whether this is a wakeup advertisement.
    pub fn is_wakeup(&self) -> bool {
        match self.version {
            BroadcastVersion::V0 { is_wakeup, .. } => is_wakeup,
            _ => false,
        }
    }

    /// The fixed format type, if present.
    pub fn fixed_format_type(&self) -> FixedFormatType {
        self.fixed_format
    }

    #[cfg(any(test, feature = "devtools"))]
    pub(crate) fn new(
        header_byte: u8,
        fixed_identity_hash: Option<[u8; V0_HEADER_HASH_LEN]>,
        root_salt: Option<[u8; V0_HEADER_SALT_LEN]>,
    ) -> Self {
        let version = BroadcastVersion::from_byte(header_byte);
        let fixed_format = match version {
            BroadcastVersion::V0 { fixed_format, .. } => fixed_format,
            _ => FixedFormatType::NoFixedFormat,
        };
        Self { version, fixed_identity_hash, root_salt, fixed_format }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    extern crate std;

    use nom::error;

    #[test]
    fn parse_header_bad_version() {
        let input = &[0x20]; // Version 1 is now bad (unsupported)
        assert_eq!(
            nom::Err::Error(error::Error { input: input.as_slice(), code: error::ErrorKind::Fail }),
            V0AdvHeader::parse(input).unwrap_err()
        );
    }

    #[test]
    fn parse_header_v0_simple() {
        let (_, header) = V0AdvHeader::parse(&[0x00]).unwrap();
        assert_eq!(V0AdvHeader::new(0x00, None, None), header);
    }

    #[test]
    fn parse_header_v0_wakeup() {
        let (_, header) = V0AdvHeader::parse(&[0x04]).unwrap();
        assert_eq!(V0AdvHeader::new(0x04, None, None), header);
    }

    #[test]
    fn parse_header_v0_with_hash() {
        let mut input = std::vec![0x10]; // 0x00 | 0x10
        let hash = [0x01, 0x02, 0x03];
        input.extend_from_slice(&hash);
        let (rem, header) = V0AdvHeader::parse(&input).unwrap();
        assert_eq!(rem.len(), 0);
        assert_eq!(V0AdvHeader::new(0x10, Some(hash), None), header);
    }

    #[test]
    fn parse_header_v0_with_salt() {
        let mut input = std::vec![0x08]; // 0x00 | 0x08
        let salt = [0xAA; V0_HEADER_SALT_LEN];
        input.extend_from_slice(&salt);
        let (rem, header) = V0AdvHeader::parse(&input).unwrap();
        assert_eq!(rem.len(), 0);
        assert_eq!(V0AdvHeader::new(0x08, None, Some(salt)), header);
    }

    #[test]
    fn parse_header_v0_with_hash_and_salt() {
        let mut input = std::vec![0x18]; // 0x00 | 0x10 | 0x08
        let hash = [0x01, 0x02, 0x03];
        let salt = [0xBB; V0_HEADER_SALT_LEN];
        input.extend_from_slice(&hash);
        input.extend_from_slice(&salt);
        let (rem, header) = V0AdvHeader::parse(&input).unwrap();
        assert_eq!(rem.len(), 0);
        assert_eq!(V0AdvHeader::new(0x18, Some(hash), Some(salt)), header);
    }

    #[test]
    fn test_v0_wakeup_fih_prefix_encoding() {
        let version = BroadcastVersion::V0 {
            has_fixed_identity_hash: true,
            has_root_salt: false,
            is_wakeup: true,
            fixed_format: FixedFormatType::NoFixedFormat,
        };
        assert_eq!(version.to_byte(), V0_WAKEUP_FIH_PREFIX);
    }
}
