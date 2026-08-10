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

/// TODO: Remove this after fully merged the ble library
#[allow(unused)]
use uuid::Uuid;

use super::BleLibError;

/// Represents a unique identifier for a Bluetooth device.
/// Apple does not provide Bluetooth address, instead, it assigns a unique identifier when the first
/// time a local manager encounters a peer device.
/// See <https://developer.apple.com/documentation/corebluetooth/cbpeer/identifier?language=objc>
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Identifier {
    #[cfg(all(target_vendor = "apple", not(feature = "jni")))]
    uuid: Uuid,
    #[cfg(any(not(target_vendor = "apple"), feature = "jni"))]
    address: BleAddress,
}

/// The type of `Identifier` depends on the platform.
#[derive(Eq, Hash, PartialEq, Clone, Default, Debug)]
#[repr(u8)]
pub enum IdentifierType {
    /// Unknown type.
    #[default]
    Unknown = 0,
    /// For iOS.
    Uuid,
    /// For Android and Windows.
    BleAddress,
}

// TODO: Remove this after fully merged the ble library
cfg_if::cfg_if! {
    if #[cfg(all(target_vendor = "apple", not(feature = "jni")))] {
        #[allow(unused)]
        impl Identifier {
            /// Returns the raw bytes representing the `Identifier`.
            pub fn as_bytes(&self) -> Vec<u8> {
                self.uuid.as_bytes().to_vec()
            }

            /// Returns the type of `Identifier`.
            pub fn get_type() -> IdentifierType {
                IdentifierType::Uuid
            }

            /// Return a Identifier.
            pub fn new(uuid: Uuid) -> Self {
                Self { uuid }
            }

            fn get_identifier(&self) -> Uuid {
                self.uuid
            }
        }
    } else {
        #[allow(unused)]
        impl Identifier {
            /// Returns the raw bytes representing the `Identifier`.
            pub fn as_bytes(&self) -> Vec<u8> {
                self.address.as_bytes().to_vec()
            }

            /// Returns the type of `Identifier`.
            pub fn get_type() -> IdentifierType {
                IdentifierType::BleAddress
            }

            /// Gets the BLE address associated with the identifier.
            pub fn ble_address(&self) -> BleAddress {
                self.address
            }

            /// Creates an identifier from BLE address.
            pub fn new(address: BleAddress) -> Self {
                Self { address }
            }
        }
    }
}

/// Represents the type of a Bluetooth Low Energy (BLE) address.
///
/// This enum is used to distinguish between public and random device addresses
/// used in BLE communication.
/// TODO: Remove this after fully merged the ble library
#[allow(unused)]
#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
pub enum BleAddressType {
    /// A device's public MAC address
    Public,
    /// A random private device address.
    Random,
}

/// Struct representing a 48-bit BLE Address and its type.
#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
pub struct BleAddress {
    val: [u8; 6],
    address_type: BleAddressType,
}

/// Struct representing a 48-bit BT Classic address.
#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
pub struct ClassicAddress([u8; 6]);

impl BleAddress {
    /// Returns the BLE Address as a byte array.
    pub fn as_bytes(&self) -> [u8; 6] {
        self.val
    }

    /// `BleAddress` constructor.
    pub fn new(val: [u8; 6], address_type: BleAddressType) -> Self {
        BleAddress { val, address_type }
    }

    /// Retrieve the type of BLE Address (public or random).
    pub fn get_type(&self) -> BleAddressType {
        self.address_type
    }

    /// Retrieve BLE Address bytes
    pub fn get_address(&self) -> [u8; 6] {
        self.val
    }

    /// Creates address string that can be consumed by Android APIs.
    pub fn to_ble_address_string(&self) -> String {
        let parts: Vec<String> = self.val.iter().map(|byte| format!("{byte:02X}")).collect();
        parts.join(":")
    }

    /// Returns the BLE Address as a 64-bit integer.
    pub fn to_u64(&self) -> u64 {
        let mut bytes = [0u8; 8];
        bytes[2..8].copy_from_slice(&self.val);
        u64::from_be_bytes(bytes)
    }
}

impl TryFrom<BleAddress> for ClassicAddress {
    type Error = BleLibError;

    fn try_from(addr: BleAddress) -> Result<Self, Self::Error> {
        match addr.address_type {
            BleAddressType::Public => Ok(ClassicAddress(addr.val)),
            BleAddressType::Random => Err(BleLibError::BadTypeConversion(String::from(
                "can't convert BLE Random address to Bluetooth Classic address.",
            ))),
        }
    }
}
