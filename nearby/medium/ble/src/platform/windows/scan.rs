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

use crate::api::identifier::{BleAddress, BleAddressType, Identifier};
use crate::api::uuids::BleUuid;
use crate::api::{BleLibError, BleResult, ScanError, ScanHandle, ScanPriority, ScanRequest};
use crate::platform::windows::utils::to_windows_le_uuid;
use crate::platform::windows::utils::BleAddressWrapper;
use async_trait::async_trait;
use log::warn;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementBytePattern, BluetoothLEAdvertisementDataTypes,
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEScanningMode,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};

/// The possible data types that we can listen for in a Windows advertisement.
#[allow(clippy::enum_variant_names)]
#[repr(u8)]
enum AdvertisementDataType {
    ServiceData16BitUuid,
    ServiceData32BitUuid,
    ServiceData128BitUuid,
}

impl TryFrom<u8> for AdvertisementDataType {
    type Error = BleLibError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x16 => Ok(AdvertisementDataType::ServiceData16BitUuid),
            0x20 => Ok(AdvertisementDataType::ServiceData32BitUuid),
            0x21 => Ok(AdvertisementDataType::ServiceData128BitUuid),
            _ => Err(BleLibError::BadTypeConversion(
                "Failed to convert data type to supported data type!".to_string(),
            )),
        }
    }
}

#[derive(Clone)]
pub(super) struct Scanner {
    watcher: Arc<BluetoothLEAdvertisementWatcher>,
}

pub(super) struct ScanHandleW {
    event_receiver: Option<mpsc::UnboundedReceiver<BleResult>>,
    handle_token: i64,
    watcher: Arc<BluetoothLEAdvertisementWatcher>,
}

#[async_trait]
impl ScanHandle for ScanHandleW {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.event_receiver.take().ok_or(ScanError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        self.watcher.Stop()?;
        self.watcher.RemoveReceived(self.handle_token)?;
        Ok(())
    }
}

impl Scanner {
    pub fn create() -> Result<Self, windows::core::Error> {
        let watcher = Arc::new(BluetoothLEAdvertisementWatcher::new()?);
        Ok(Self { watcher })
    }

    pub fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        self.set_scan_mode(request.scan_priority)?;
        let filter = request.scan_filter;
        self.set_allow_extended_adv(filter.allow_extended_adv)?;
        self.set_uuid_filter(filter.uuid.uuid)?;
        let (tx, rx) = mpsc::unbounded_channel();
        // Scanning callback
        let handler: TypedEventHandler<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementReceivedEventArgs,
        > = TypedEventHandler::new(
            move |_, args: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let parse_data = Scanner::extract_and_parse_advertisement_data(args);
                    if let Ok(result) = parse_data {
                        if tx.send(result).is_err() {
                            warn!("Receiver closed!");
                        }
                    }
                }
                Ok(())
            },
        );
        let handle_token = self.watcher.Received(&handler)?;
        self.watcher.Start()?;
        Ok(Box::new(ScanHandleW {
            event_receiver: Some(rx),
            handle_token,
            watcher: self.watcher.clone(),
        }))
    }

    fn set_scan_mode(&self, priority: ScanPriority) -> Result<(), ScanError> {
        self.watcher.SetScanningMode(BluetoothLEScanningMode::from(priority))?;
        Ok(())
    }

    fn set_allow_extended_adv(&self, allow: bool) -> Result<(), ScanError> {
        self.watcher.SetAllowExtendedAdvertisements(allow)?;
        Ok(())
    }

    fn set_uuid_filter(&self, uuid: BleUuid) -> Result<(), ScanError> {
        let adv_filter = self.watcher.AdvertisementFilter()?;
        // Add filter to the advertisement
        let writer = DataWriter::new()?;
        let windows_uuid = to_windows_le_uuid(uuid);
        let mut data_type = BluetoothLEAdvertisementDataTypes::ServiceData16BitUuids()?;
        match windows_uuid {
            BleUuid::Uuid16(two_byte) => {
                writer.WriteUInt16(u16::from_be_bytes(two_byte))?;
            }
            BleUuid::Uuid32(four_byte) => {
                writer.WriteUInt32(u32::from_be_bytes(four_byte))?;
                data_type = BluetoothLEAdvertisementDataTypes::ServiceData32BitUuids()?;
            }
            BleUuid::Uuid128(_sixteen_byte) => {
                todo!()
            }
        }
        let buffer = writer.DetachBuffer()?;
        let pattern = BluetoothLEAdvertisementBytePattern::Create(data_type, 0, &buffer)?;
        adv_filter.BytePatterns()?.Append(&pattern)?;
        Ok(())
    }

    fn extract_and_parse_advertisement_data(
        args: &BluetoothLEAdvertisementReceivedEventArgs,
    ) -> Result<BleResult, BleLibError> {
        let mut map: HashMap<BleUuid, Vec<u8>> = HashMap::new();
        let adv = args.Advertisement()?;
        let data_sections = adv.DataSections()?;
        for data in data_sections {
            let buf = data.Data()?;
            let reader = DataReader::FromBuffer(&buf)?;
            let data_type: AdvertisementDataType = data.DataType().unwrap_or(0u8).try_into()?;
            match data_type {
                AdvertisementDataType::ServiceData16BitUuid => {
                    let uuid = reader.ReadUInt16()?.to_le_bytes();
                    let len = reader.UnconsumedBufferLength()? as usize;
                    let mut value = vec![0; len];
                    reader.ReadBytes(value.as_mut_slice())?;
                    let _ = map.insert(BleUuid::Uuid16(uuid), value);
                }
                AdvertisementDataType::ServiceData32BitUuid => {
                    todo!()
                }
                AdvertisementDataType::ServiceData128BitUuid => {
                    todo!()
                }
            };
        }
        let tx_power =
            args.TransmitPowerLevelInDBm().ok().and_then(|val_ref| val_ref.GetInt16().ok());
        let address = args.BluetoothAddress()?;
        let address_type = args.BluetoothAddressType()?;
        let kind = BleAddressType::try_from(address_type)?;
        let rssi = args.RawSignalStrengthInDBm()?;
        let converted_address: BleAddressWrapper = address.try_into()?;
        let result = BleResult {
            identifier: Identifier::new(BleAddress::new(converted_address.0, kind)),
            data: map,
            tx_power_level: tx_power,
            rssi: Some(rssi),
        };
        Ok(result)
    }
}
