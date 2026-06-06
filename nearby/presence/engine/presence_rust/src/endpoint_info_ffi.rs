// Copyright 2025 Google LLC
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

use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::fused_discovery_engine::endpoint_info::EndpointInfo;
use ble::api::identifier::Identifier;
use log::error;
use std::collections::HashMap;
use std::ops::Not;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Returns the singleton Map, which maps from an `EndpointId` to an `EndpointInfo`.
/// The access to the map is thread-safe with the lock-protection.
/// Returns None if lock is poisoned.
fn get_endpoint_infos() -> Option<MutexGuard<'static, HashMap<EndpointId, EndpointInfo>>> {
    static INFO_MAP: OnceLock<Mutex<HashMap<EndpointId, EndpointInfo>>> = OnceLock::new();
    match INFO_MAP.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        Ok(guarded_map) => Some(guarded_map),
        Err(e) => {
            error!("Endpoint Infos lock is poisoned: {e}");
            None
        }
    }
}

/// Adds an EndpointInfo.
pub fn endpoint_info_insert(endpoint_id: EndpointId, endpoint_info: EndpointInfo) {
    if let Some(mut infos) = get_endpoint_infos() {
        let _ = infos.insert(endpoint_id, endpoint_info);
    }
}

/// Max length of a Peripheral ID.
pub const PERIPHERAL_ID_MAX_SIZE: usize = 32;
/// Peripheral ID type UUID.
pub const PERIPHERAL_ID_TYPE_UUID: u8 = 1;
/// Peripheral ID type MAC Address.
pub const PERIPHERAL_ID_TYPE_MAC: u8 = 2;
/// Pass EndpointInfo through FFI.
#[repr(C)]
pub struct EndpointInfoFfi {
    /// byte array of a Peripheral ID.
    pub peripheral_id: [u8; PERIPHERAL_ID_MAX_SIZE],
    /// Size of peripheral ID.
    pub peripheral_id_size: u32,
    /// type of peripheral ID.
    /// The value is interpreted by `PERIPHERAL_ID_TYPE_UUID` and `PERIPHERAL_ID_TYPE_MAC`.
    pub peripheral_id_type: u8,
    /// PSM for L2CAP.
    pub psm: u16,
    /// Self's Unique ID.
    pub endpoint_id: u32,
    /// True if this is a valid Endpoint Info.
    pub valid: bool,
}

/// Constructs a `EndpointInfoFfi` from `(&EndpointId, &EndpointInfo)`.
impl From<(&EndpointId, &EndpointInfo)> for EndpointInfoFfi {
    fn from(value: (&EndpointId, &EndpointInfo)) -> Self {
        let peripheral_id = &value.1.peripheral_id;
        let peripheral_id_size = peripheral_id.len() as u32;
        let peripheral_id_type: u8 = Identifier::get_type() as u8;
        let valid = value.1.psm.is_some()
            && peripheral_id.is_empty().not()
            && peripheral_id.len() <= PERIPHERAL_ID_MAX_SIZE;
        let mut peripheral_id_buf = vec![0; PERIPHERAL_ID_MAX_SIZE];
        if let Some(peripheral_id_slice) = peripheral_id_buf.get_mut(..peripheral_id_size as usize)
        {
            peripheral_id_slice.copy_from_slice(peripheral_id);
        } else {
            error!(
                "Peripheral id out of range {} > {} ",
                peripheral_id.len(),
                PERIPHERAL_ID_MAX_SIZE
            );
        }
        let psm = value.1.psm.unwrap_or(0);
        Self {
            peripheral_id: peripheral_id_buf.try_into().unwrap_or([0; PERIPHERAL_ID_MAX_SIZE]),
            peripheral_id_size,
            peripheral_id_type,
            psm,
            endpoint_id: value.0.as_u32(),
            valid,
        }
    }
}

/// Returns an `EndpointInfo` with the input if `endpoint_id`.
#[no_mangle]
pub extern "C" fn endpoint_info_retrieve(endpoint_id: u32) -> EndpointInfoFfi {
    let mut info_ffi = EndpointInfoFfi::from((&EndpointId::default(), &EndpointInfo::default()));
    info_ffi.valid = false;
    if let Some(infos) = get_endpoint_infos() {
        if let Some(info) = infos.get(&EndpointId::from_u32(endpoint_id)) {
            info_ffi = (&(EndpointId::from_u32(endpoint_id)), info).into();
            info_ffi.valid = true;
        }
    }
    info_ffi
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod test {
    use crate::endpoint_info_ffi::{
        endpoint_info_insert, endpoint_info_retrieve, PERIPHERAL_ID_MAX_SIZE,
    };
    use crate::fused_discovery_engine::endpoint_id::EndpointId;
    use crate::fused_discovery_engine::endpoint_info::EndpointInfo;
    const PERIPHERAL_ID_SIZE: usize = 16;

    #[test]
    fn test() {
        let endpoint_id = EndpointId::from_u32(1);
        let info = EndpointInfo { peripheral_id: [2; PERIPHERAL_ID_SIZE].into(), psm: Some(3) };
        endpoint_info_insert(endpoint_id, info);
        let info_ffi = endpoint_info_retrieve(1);
        assert!(info_ffi.valid);
        assert_eq!(info_ffi.endpoint_id, 1);
        let expected_peripheral_id: [u8; PERIPHERAL_ID_MAX_SIZE] =
            [[2u8; PERIPHERAL_ID_SIZE], [0; PERIPHERAL_ID_MAX_SIZE - PERIPHERAL_ID_SIZE]]
                .concat()
                .try_into()
                .unwrap();
        assert_eq!(info_ffi.peripheral_id, expected_peripheral_id);
        assert_eq!(info_ffi.psm, 3);
    }
}
