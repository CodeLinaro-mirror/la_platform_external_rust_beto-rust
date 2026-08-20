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

use crate::api::uuids::BleUuid;
use crate::api::uuids::BleUuidType::{ServiceDataUuid, ServiceUuid};
use crate::api::{
    AdvertiseError, AdvertisingState, BleLibError, BleResult, BleState, ScanError, ScanFilter,
    ScanningState,
};
use crate::platform::macos::central_manager_delegate::Peripheral;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use log::warn;
use objc2::rc::Retained;
use objc2_core_bluetooth::{CBManagerState, CBUUID};
use objc2_foundation::NSData;
use std::collections::HashMap;

#[allow(unsafe_code)]
impl From<&BleUuid> for Retained<CBUUID> {
    fn from(ble_uuid: &BleUuid) -> Self {
        // SAFETY:
        // 1. We know that `ble_uuid` is a valid `BleUuid` object.
        // 2. The `UUIDWithData` method is a valid method on `CBUUID`.
        // The method call `UUIDWithData` is inherently unsafe since it is calling Objective-C methods from Rust.
        unsafe { CBUUID::UUIDWithData(&NSData::with_bytes(ble_uuid.to_bytes())) }
    }
}

#[allow(unsafe_code)]
impl TryFrom<&CBUUID> for BleUuid {
    type Error = BleLibError;
    fn try_from(value: &CBUUID) -> Result<Self, Self::Error> {
        // SAFETY:
        // 1. We know that `value` is a valid `CBUUID` object.
        // 2. The `UUIDString` method is a valid method on `CBUUID`.
        // The method call `UUIDString` is inherently unsafe since it is calling Objective-C methods from Rust.
        let uuid_str = unsafe { value.UUIDString().to_string() };
        match hex::decode(uuid_str) {
            Ok(bytes) => match bytes.len() {
                2 => bytes.try_into().map(BleUuid::Uuid16).map_err(|e| {
                    BleLibError::BadTypeConversion(format!("Failed to convert to Uuid16: {e:?}"))
                }),
                4 => bytes.try_into().map(BleUuid::Uuid32).map_err(|e| {
                    BleLibError::BadTypeConversion(format!("Failed to convert to Uuid32: {e:?}"))
                }),
                16 => bytes.try_into().map(BleUuid::Uuid128).map_err(|e| {
                    BleLibError::BadTypeConversion(format!("Failed to convert to Uuid128: {e:?}"))
                }),
                _ => Err(BleLibError::BadTypeConversion(String::from("Wrong CBUUID length"))),
            },
            Err(e) => Err(BleLibError::BadTypeConversion(e.to_string())),
        }
    }
}

impl From<CBManagerState> for AdvertisingState {
    fn from(state: CBManagerState) -> Self {
        match state {
            CBManagerState::PoweredOn => AdvertisingState::On,
            CBManagerState::PoweredOff => AdvertisingState::Off,
            _ => AdvertisingState::Unknown,
        }
    }
}

impl From<CBManagerState> for ScanningState {
    fn from(state: CBManagerState) -> Self {
        match state {
            CBManagerState::PoweredOn => ScanningState::On,
            CBManagerState::PoweredOff => ScanningState::Off,
            _ => ScanningState::Unknown,
        }
    }
}

impl From<CBManagerState> for BleState {
    fn from(state: CBManagerState) -> Self {
        match state {
            CBManagerState::PoweredOn => {
                BleState { advertise: AdvertisingState::On, scan: ScanningState::On }
            }
            CBManagerState::PoweredOff => {
                BleState { advertise: AdvertisingState::Off, scan: ScanningState::Off }
            }
            _ => BleState { advertise: AdvertisingState::Unknown, scan: ScanningState::Unknown },
        }
    }
}

impl From<ScanError> for BleLibError {
    fn from(error: ScanError) -> Self {
        match error {
            ScanError::FailedToStart => {
                BleLibError::Internal("Failed to start scanning".to_string())
            }
            ScanError::FailedToStop => BleLibError::Internal("Failed to stop scanning".to_string()),
            ScanError::GeneralError => BleLibError::Internal("General scan error".to_string()),
            ScanError::BluetoothDisabled => BleLibError::Internal("Bluetooth disabled".to_string()),
            ScanError::FeatureUnsupported => {
                BleLibError::Internal("Scan feature not supported".to_string())
            }
            ScanError::InternalError(_) => {
                BleLibError::Internal("Scan internal error.".to_string())
            }
            ScanError::OutOfHardwareResources => {
                BleLibError::Internal("Scan out of hardware resources error.".to_string())
            }
            ScanError::ShouldBeCalledOnlyOnce => {
                BleLibError::Internal("Function should be called only once error.".to_string())
            }
        }
    }
}

impl From<AdvertiseError> for BleLibError {
    fn from(error: AdvertiseError) -> Self {
        match error {
            AdvertiseError::FailedToStart => {
                BleLibError::Internal("Failed to start advertising".to_string())
            }
            AdvertiseError::FailedToStop => {
                BleLibError::Internal("Failed to stop advertising".to_string())
            }
            AdvertiseError::BluetoothDisabled => {
                BleLibError::Internal("Bluetooth disabled".to_string())
            }
            AdvertiseError::FeatureUnsupported => {
                BleLibError::Internal("Advertising feature not supported".to_string())
            }
            AdvertiseError::InternalError(_) => {
                BleLibError::Internal("Advertising internal error.".to_string())
            }
            AdvertiseError::TooManyAdvertisers => {
                BleLibError::Internal("Too many advertisers error.".to_string())
            }
        }
    }
}

/// Converts a `Peripheral` object to a `BleResult` based on the provided `ScanFilter`.
///
/// This function extracts relevant data from the `Peripheral` and constructs a `BleResult`
/// object.
///
/// **Important Note:** Some advertisers use the local name to store service data values.
/// In these cases, the service data map is initially empty, and the UUID is found in the service UUID list.
/// If the user filters for a service data UUID, this function checks the local name, decodes it,
/// and saves the decoded data to the service data map.
//TODO: Remove this annotation when caller code is checked in
#[allow(unused)]
pub(crate) fn peripheral_to_ble_result(
    value: Peripheral,
    filter: &ScanFilter,
) -> Result<BleResult, ScanError> {
    let filter_uuid = &filter.uuid.uuid;
    let service_uuids = value.service_uuids;
    let map: HashMap<BleUuid, Vec<u8>> = match &filter.uuid.uuid_type {
        ServiceDataUuid => {
            let mut data_map = value.service_data.clone();
            // Spec precedence: return service data directly if present (even if empty).
            // If missing, fallback to local name.
            match data_map.get(filter_uuid) {
                // Present but empty -> ignore broadcast per spec.
                Some(data) if data.is_empty() => HashMap::new(),
                Some(_) => data_map,
                // Missing -> fallback to Complete Local Name if the service is advertised.
                None => {
                    if service_uuids.contains(filter_uuid) {
                        if let Some(name) = &value.local_name {
                            // Decode the fallback name using standard Base64 per Unified Protocol spec.
                            if let Ok(decoded_data) = STANDARD.decode(name.as_str()) {
                                let _ = data_map.insert(*filter_uuid, decoded_data);
                            } else {
                                warn!(
                                    "Failed to decode service_data for {filter_uuid:?}, local name is: {name:?}"
                                );
                            }
                        }
                    }
                    data_map
                }
            }
        }
        ServiceUuid => {
            if service_uuids.contains(filter_uuid) {
                HashMap::from([(*filter_uuid, Vec::new())])
            } else {
                HashMap::new()
            }
        }
    };

    // The data map should never be empty, as the filter UUID is expected to be present as a key.
    if map.is_empty() {
        warn!("Should contain the filter UUID as key in the data map.");
        return Err(ScanError::GeneralError);
    }

    Ok(BleResult {
        identifier: value.identifier,
        data: map,
        tx_power_level: value.tx_power_level,
        rssi: value.rssi,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[allow(unsafe_code)]
mod tests {
    use super::*;
    use crate::api::identifier::Identifier;
    use crate::api::uuids::TypedBleUuid;
    use uuid::Uuid;

    #[test]
    fn test_cbuuid_conversion() {
        let ble_uuid = BleUuid::Uuid16([0xf1, 0xfc]);
        let cb_uuid: Retained<CBUUID> = Retained::from(&ble_uuid);
        unsafe {
            assert_eq!(cb_uuid.data().len(), 2);
            assert_eq!(&cb_uuid.data(), &NSData::with_bytes(ble_uuid.to_bytes()));
        }

        let ble_uuid_expand = BleUuid::Uuid128(ble_uuid.to_uuid().unwrap().into_bytes());
        let cb_uuid: Retained<CBUUID> = Retained::from(&ble_uuid_expand);
        unsafe {
            assert_eq!(cb_uuid.data().len(), 16);
            assert_eq!(&cb_uuid.data(), &NSData::with_bytes(ble_uuid_expand.to_bytes()));
        }

        let ble_uuid = BleUuid::Uuid32([0xf1, 0xfc, 0x12, 0x13]);
        let cb_uuid: Retained<CBUUID> = Retained::from(&ble_uuid);
        unsafe {
            assert_eq!(cb_uuid.data().len(), 4);
            assert_eq!(&cb_uuid.data(), &NSData::with_bytes(ble_uuid.to_bytes()));
        }
    }

    #[test]
    fn test_ble_uuid_eq() {
        let ble_uuid1 = BleUuid::Uuid16([0xf1, 0xfc]);
        let ble_uuid2 = BleUuid::Uuid16([0xf1, 0xfc]);
        assert_eq!(ble_uuid1, ble_uuid2);
    }

    #[test]
    fn test_service_data_in_local_name() {
        let filter_uuid: [u8; 2] = [0xf1, 0xfc];
        let local_name = "YWI=";
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![BleUuid::Uuid16(filter_uuid), BleUuid::Uuid16([0xaa, 0xbb])],
            service_data: HashMap::new(),
            tx_power_level: Some(-10),
            rssi: Some(-55),
            local_name: Some(local_name.to_string()),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: BleUuid::Uuid16(filter_uuid), uuid_type: ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let expected_data =
            HashMap::from([(BleUuid::Uuid16(filter_uuid), STANDARD.decode(local_name).unwrap())]);
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_ok());
        let ble_result = result.unwrap();
        assert_eq!(ble_result.tx_power_level, Some(-10));
        assert_eq!(ble_result.rssi, Some(-55));
        assert_eq!(ble_result.data, expected_data);
    }

    #[test]
    fn test_service_data_in_data() {
        let filter_uuid: [u8; 2] = [0xf1, 0xfc];
        let mut service_data = HashMap::new();
        let data = vec![1, 2, 3];
        let _ = service_data.insert(BleUuid::Uuid16(filter_uuid), data.clone());
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: Vec::default(),
            service_data,
            local_name: None,
            tx_power_level: None,
            rssi: Some(-65),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: BleUuid::Uuid16(filter_uuid), uuid_type: ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_ok());
        let ble_result = result.unwrap();
        assert_eq!(ble_result.data.get(&filter.uuid.uuid), Some(&data));
    }

    #[test]
    fn test_service_data_found_without_name() {
        let filter_uuid = BleUuid::Uuid16([0xf1, 0xfc]);
        let filter_typed_uuid = TypedBleUuid { uuid: filter_uuid, uuid_type: ServiceDataUuid };
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![filter_uuid],
            service_data: HashMap::new(),
            local_name: None,
            tx_power_level: None,
            rssi: Some(-60),
        };
        let filter = ScanFilter {
            uuid: filter_typed_uuid,
            allow_extended_adv: false,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_err());
    }

    #[test]
    fn test_uuid_not_found() {
        let filter_uuid = BleUuid::Uuid16([0xf1, 0xfc]);
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![BleUuid::Uuid16([0xaa, 0xbb])],
            service_data: HashMap::new(),
            local_name: None,
            tx_power_level: None,
            rssi: Some(-60),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: filter_uuid, uuid_type: ServiceDataUuid },
            allow_extended_adv: false,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_err());
    }

    #[test]
    fn test_service_uuids() {
        let filter_uuid = BleUuid::Uuid16([0xf1, 0xfc]);
        let second_uuid = BleUuid::Uuid16([0xaa, 0xbb]);
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![filter_uuid, second_uuid],
            service_data: HashMap::new(),
            local_name: None,
            tx_power_level: None,
            rssi: Some(-60),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: filter_uuid, uuid_type: ServiceUuid },
            allow_extended_adv: false,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        let expected_data = HashMap::from([(filter_uuid, Vec::new())]);
        assert_eq!(result.unwrap().data, expected_data);
    }

    #[test]
    fn test_service_data_present_ignores_local_name() {
        let filter_uuid: [u8; 2] = [0xf1, 0xfc];
        let mut service_data = HashMap::new();
        let data = vec![1, 2, 3];
        let _ = service_data.insert(BleUuid::Uuid16(filter_uuid), data.clone());
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![BleUuid::Uuid16(filter_uuid)],
            service_data,
            local_name: Some("YWI=".to_string()), // "YWI=" is valid base64, but should be ignored
            tx_power_level: None,
            rssi: Some(-65),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: BleUuid::Uuid16(filter_uuid), uuid_type: ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_ok());
        let ble_result = result.unwrap();
        assert_eq!(ble_result.data.get(&filter.uuid.uuid), Some(&data));
    }

    #[test]
    fn test_service_data_present_but_empty_fails_and_does_not_fallback() {
        let filter_uuid: [u8; 2] = [0xf1, 0xfc];
        let mut service_data = HashMap::new();
        let _ = service_data.insert(BleUuid::Uuid16(filter_uuid), Vec::new());
        let peripheral = Peripheral {
            identifier: Identifier::new(Uuid::default()),
            service_uuids: vec![BleUuid::Uuid16(filter_uuid)],
            service_data,
            local_name: Some("YWI=".to_string()), // valid base64, but should not fallback
            tx_power_level: None,
            rssi: Some(-65),
        };
        let filter = ScanFilter {
            uuid: TypedBleUuid { uuid: BleUuid::Uuid16(filter_uuid), uuid_type: ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let result = peripheral_to_ble_result(peripheral, &filter);
        assert!(result.is_err());
    }
}
