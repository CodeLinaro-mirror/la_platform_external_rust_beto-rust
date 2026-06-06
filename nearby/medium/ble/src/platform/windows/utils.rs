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

use crate::api::identifier::BleAddressType;
use crate::api::uuids::BleUuid;
use crate::api::{BleLibError, ScanPriority};
use windows::Devices::Bluetooth::Advertisement::BluetoothLEScanningMode;
use windows::Devices::Bluetooth::BluetoothAddressType;
/// UUIDs are encoded in BT frames in little-endian order.
/// Perform necessary endianness conversions for Windows.
pub(in crate::platform::windows) const fn to_windows_le_uuid(uuid: BleUuid) -> BleUuid {
    match uuid {
        BleUuid::Uuid16(two_bytes) => BleUuid::Uuid16(u16::from_be_bytes(two_bytes).to_le_bytes()),
        BleUuid::Uuid32(four_bytes) => {
            BleUuid::Uuid32(u32::from_be_bytes(four_bytes).to_le_bytes())
        }
        BleUuid::Uuid128(sixteen_bytes) => {
            BleUuid::Uuid128(u128::from_be_bytes(sixteen_bytes).to_le_bytes())
        }
    }
}

/// Converts Windows `BluetoothLEScanningMode` to `ScanPriority` used in this library
// Detailed at https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.advertisement.bluetoothlescanningmode?view=winrt-26100
impl From<ScanPriority> for BluetoothLEScanningMode {
    fn from(priority: ScanPriority) -> Self {
        match priority {
            ScanPriority::LowLatency => BluetoothLEScanningMode::Active,
            ScanPriority::Balanced => BluetoothLEScanningMode::Passive,
            ScanPriority::LowPower => BluetoothLEScanningMode::Passive,
            ScanPriority::Passive => BluetoothLEScanningMode::None,
        }
    }
}

impl TryFrom<BluetoothAddressType> for BleAddressType {
    type Error = BleLibError;

    fn try_from(kind: BluetoothAddressType) -> Result<Self, Self::Error> {
        match kind {
            BluetoothAddressType::Public => Ok(BleAddressType::Public),
            BluetoothAddressType::Random => Ok(BleAddressType::Random),
            BluetoothAddressType::Unspecified => Err(BleLibError::BadTypeConversion(String::from(
                "Attempting to construct `BleAddressType` with device \
                advertising Unspecified address type.",
            ))),
            _ => Err(BleLibError::Internal(format!(
                "Attempting to construct `BleAddressType` with device \
                advertising invalid address type {}.",
                kind.0,
            ))),
        }
    }
}

pub(super) struct BleAddressWrapper(pub(super) [u8; 6]);

impl BleAddressWrapper {
    /// The maximum value that can be contained in 48 bits.
    const MAX_VALUE: u64 = (1 << 48) - 1;
}

impl TryFrom<u64> for BleAddressWrapper {
    type Error = BleLibError;

    fn try_from(address: u64) -> Result<Self, Self::Error> {
        // There's more than 48 bits of data.
        if address > Self::MAX_VALUE {
            return Err(BleLibError::BadTypeConversion("u64 -> BleAddress".to_string()));
        }

        let mut buffer = [0u8; 6];
        // Windows is little-endian.
        buffer.copy_from_slice(&address.to_le_bytes()[2..]);
        Ok(BleAddressWrapper(buffer))
    }
}

#[cfg(test)]
mod test {
    use super::{to_windows_le_uuid, BleUuid, BluetoothLEScanningMode, ScanPriority};

    #[test]
    fn test_from_uuid16() {
        let bytes: [u8; 2] = [0x12, 0x34];
        let input_uuid = BleUuid::Uuid16(bytes);
        let expected_output = BleUuid::Uuid16([0x34, 0x12]);
        let actual_output = to_windows_le_uuid(input_uuid);
        assert_eq!(actual_output, expected_output);
    }

    #[test]
    fn test_from_uuid32() {
        let bytes: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
        let input_uuid = BleUuid::Uuid32(bytes);
        let expected_output = BleUuid::Uuid32([0x78, 0x56, 0x34, 0x12]); // Byte-swapped for little-endian
        let actual_output = to_windows_le_uuid(input_uuid);
        assert_eq!(actual_output, expected_output);
    }

    #[test]
    fn test_from_uuid128() {
        let bytes: [u8; 16] = [
            0x12, 0x34, 0x56, 0x78, 0x90, 0xAB, 0xCD, 0xEF, 0x12, 0x34, 0x56, 0x78, 0x90, 0xAB,
            0xCD, 0xEF,
        ];
        let input_uuid = BleUuid::Uuid128(bytes);
        let expected_output = BleUuid::Uuid128([
            0xEF, 0xCD, 0xAB, 0x90, 0x78, 0x56, 0x34, 0x12, 0xEF, 0xCD, 0xAB, 0x90, 0x78, 0x56,
            0x34, 0x12,
        ]);
        let actual_output = to_windows_le_uuid(input_uuid);
        assert_eq!(actual_output, expected_output);
    }

    #[test]
    fn test_to_windows_scan_mode() {
        assert_eq!(
            BluetoothLEScanningMode::from(ScanPriority::LowLatency),
            BluetoothLEScanningMode::Active
        );
        assert_eq!(
            BluetoothLEScanningMode::from(ScanPriority::Balanced),
            BluetoothLEScanningMode::Passive
        );
        assert_eq!(
            BluetoothLEScanningMode::from(ScanPriority::LowPower),
            BluetoothLEScanningMode::Passive
        );
        assert_eq!(
            BluetoothLEScanningMode::from(ScanPriority::Passive),
            BluetoothLEScanningMode::None
        );
    }
}
