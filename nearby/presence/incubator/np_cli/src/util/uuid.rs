// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#[allow(unused)]
#[derive(Debug, Eq, Hash, PartialEq, Clone)]
pub(crate) enum BleUuid {
    Uuid16([u8; 2]),
    Uuid32([u8; 4]),
    Uuid128([u8; 16]),
}

impl BleUuid {
    #[allow(unused)]
    pub(crate) fn to_uuid(&self) -> uuid::Uuid {
        match self {
            BleUuid::Uuid16(two_byte) => expand_shortest_uuid(two_byte),
            BleUuid::Uuid32(four_byte) => expand_short_uuid(four_byte),
            BleUuid::Uuid128(sixteen_byte) => uuid::Uuid::from_slice(sixteen_byte).unwrap(),
        }
    }
}

/// Convert a 16-bit BLE UUID to the full UUID
#[allow(unused)]
pub(crate) const fn expand_shortest_uuid(short: &[u8; 2]) -> uuid::Uuid {
    // BLE UUID used for short UUIDs
    let mut uuid = [
        0x00_u8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b,
        0x34, 0xfb,
    ];
    uuid[2] = short[0];
    uuid[3] = short[1];
    uuid::Uuid::from_bytes(uuid)
}

/// Convert a 32-bit BLE UUID to the full UUID
#[allow(unused)]
pub(crate) const fn expand_short_uuid(short: &[u8; 4]) -> uuid::Uuid {
    // BLE UUID used for short UUIDs
    let mut uuid = [
        0x00_u8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b,
        0x34, 0xfb,
    ];
    uuid[0] = short[0];
    uuid[1] = short[1];
    uuid[2] = short[2];
    uuid[3] = short[3];
    uuid::Uuid::from_bytes(uuid)
}
