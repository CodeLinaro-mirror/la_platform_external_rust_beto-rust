// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use std::fmt;
use uuid::{Error, Uuid};

const BASE_UUID: [u8; 16] = [
    0x00_u8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34,
    0xfb,
];

/// In BLE, service_data_uuid and service_uuids different purposes.
///
#[derive(Debug, Default, Eq, Hash, PartialEq, Clone, Copy)]
pub enum BleUuidType {
    /// In BLE advertisement, service_uuids contains only UUIDs
    #[default]
    ServiceDataUuid,
    /// In BLE advertisement, service_data contains a UUID, followed by actual data associated with
    /// it, usually in bytes format.
    ServiceUuid,
}
/// Represents a BLE Universally Unique Identifier (UUID).
#[derive(Debug, Eq, Hash, PartialEq, Clone, Copy)]
pub enum BleUuid {
    /// Represents a 16-bit UUID, stored as a 2-bytes array.
    Uuid16([u8; 2]),
    /// Represents a 32-bit UUID, stored as a 4-bytes array.
    Uuid32([u8; 4]),
    /// Represents a 128-bit UUID, stored as a 16-bytes array.
    Uuid128([u8; 16]),
}

impl Default for BleUuid {
    fn default() -> Self {
        Self::Uuid16([0, 2])
    }
}

/// Represents a BLE UUID with its associated type.
#[derive(Debug, Default, Eq, Hash, PartialEq, Clone, Copy)]
pub struct TypedBleUuid {
    /// The BLE UUID.
    pub uuid: BleUuid,
    /// The type of the BLE UUID.
    pub uuid_type: BleUuidType,
}

impl BleUuid {
    /// Converts the `BleUuid` to a byte slice.
    ///
    /// This function provides a convenient way to access the raw byte representation of the UUID,
    /// regardless of its length (16-bit, 32-bit, or 128-bit).
    pub fn to_bytes(&self) -> &[u8] {
        match self {
            BleUuid::Uuid16(bytes) => bytes,
            BleUuid::Uuid32(bytes) => bytes,
            BleUuid::Uuid128(bytes) => bytes,
        }
    }

    //TODO: Remove this annotation when caller code is checked in
    #[allow(unused)]
    /// Convert to uuid.
    pub fn to_uuid(&self) -> Result<Uuid, Error> {
        match self {
            BleUuid::Uuid16(two_bytes) => Ok(expand_shortest_uuid(two_bytes)),
            BleUuid::Uuid32(four_bytes) => Ok(expand_short_uuid(four_bytes)),
            BleUuid::Uuid128(sixteen_bytes) => Uuid::from_slice(sixteen_bytes),
        }
    }
}

impl fmt::Display for BleUuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BleUuid::Uuid16(bytes) => {
                write!(f, "{:02X}{:02X}", bytes[0], bytes[1])
            }
            BleUuid::Uuid32(bytes) => {
                write!(f, "{:02X}{:02X}{:02X}{:02X}", bytes[0], bytes[1], bytes[2], bytes[3])
            }
            BleUuid::Uuid128(bytes) => {
                for (i, byte) in bytes.iter().enumerate() {
                    write!(f, "{byte:02X}")?;
                    if i == 3 || i == 5 || i == 7 || i == 9 {
                        write!(f, "-")?;
                    }
                }
                Ok(())
            }
        }
    }
}

/// Convert a 16-bit BLE UUID to the full UUID
/// A 16-bit UUID alias can be converted to its 128-bit equivalent by padding the high-order bits with zeroes. `0xABCD`
/// becomes `0x0000ABCD`. So we can replace the 3rd and 4th bytes of the base UUID with it. `0xABCD`
/// becomes `0000ABCD-0000-1000-8000-00805F9B34FB`.
#[allow(unused)]
pub(crate) fn expand_shortest_uuid(short: &[u8; 2]) -> Uuid {
    let mut uuid: [u8; 16] = BASE_UUID;
    uuid[2] = short[0];
    uuid[3] = short[1];

    Uuid::from_bytes(uuid)
}

/// Convert a 32-bit BLE UUID to the full UUID
/// A 32-bit UUID alias can then be converted to its full 128-bit equivalent by placing it in the
/// first 4 Bytes of the Base UUID. `0x1234ABCD` would become `1234ABCD-0000-1000-8000-00805F9B34FB`.
#[allow(unused)]
pub(crate) fn expand_short_uuid(short: &[u8; 4]) -> Uuid {
    let mut uuid: [u8; 16] = BASE_UUID;
    uuid[0] = short[0];
    uuid[1] = short[1];
    uuid[2] = short[2];
    uuid[3] = short[3];

    Uuid::from_bytes(uuid)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_16bit_conversion() {
        let np_uuid: [u8; 2] = [0xFC, 0xF1];
        let res = BleUuid::Uuid16(np_uuid).to_uuid().unwrap().to_string();
        assert_eq!(res, "0000fcf1-0000-1000-8000-00805f9b34fb");
    }

    #[test]
    fn test_32bit_conversion() {
        let uuid: [u8; 4] = [0x11, 0x22, 0xFC, 0xF1];
        let res = BleUuid::Uuid32(uuid).to_uuid().unwrap().to_string();
        assert_eq!(res, "1122fcf1-0000-1000-8000-00805f9b34fb");
    }

    #[test]
    fn test_128bit_conversion() {
        let uuid: [u8; 16] = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x1A, 0x1B, 0x1C, 0x1D,
            0x1E, 0x1F,
        ];
        let res = BleUuid::Uuid128(uuid).to_uuid().unwrap().to_string();
        assert_eq!(res, "00112233-4455-6677-8899-1a1b1c1d1e1f");
    }
}
