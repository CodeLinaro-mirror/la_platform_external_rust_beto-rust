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

use crate::api::uuids::BleUuid;
use crate::api::{AdvertiseError, AdvertiseHandle, AdvertiseRequest, Capabilities};
use crate::platform::windows::WindowsError;
use async_trait::async_trait;
use log::{info, warn};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{watch, Mutex};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementDataSection, BluetoothLEAdvertisementDataTypes,
    BluetoothLEAdvertisementPublisher, BluetoothLEAdvertisementPublisherStatus,
    BluetoothLEAdvertisementPublisherStatusChangedEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataWriter;

pub(super) struct AdvertiseHandleW {
    handle_token: i64,
    publisher: Arc<Mutex<BluetoothLEAdvertisementPublisher>>,
}

#[async_trait]
impl AdvertiseHandle for AdvertiseHandleW {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        let publisher = self.publisher.lock().await;
        publisher.Stop()?;
        publisher.RemoveStatusChanged(self.handle_token)?;
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Advertiser {
    publisher: Arc<Mutex<BluetoothLEAdvertisementPublisher>>,
    capabilities: Capabilities,
}

impl Advertiser {
    pub fn new(capabilities: Capabilities) -> Result<Self, WindowsError> {
        let publisher = BluetoothLEAdvertisementPublisher::new()?;
        Ok(Self { publisher: Arc::new(Mutex::new(publisher)), capabilities })
    }

    pub async fn start(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let publisher = self.publisher.lock().await;
        Self::set_extended_adv(publisher.borrow(), request.is_extended_adv, &self.capabilities)?;
        Self::set_data(publisher.borrow(), &request.data)?;
        let status = publisher.Status()?;
        let (tx, mut rx) = watch::channel(status);
        // Listens to the broadcast status change
        let handle_token = {
            let handler: TypedEventHandler<
                BluetoothLEAdvertisementPublisher,
                BluetoothLEAdvertisementPublisherStatusChangedEventArgs,
            > = TypedEventHandler::new(
                move |_,
                      args: windows::core::Ref<
                    BluetoothLEAdvertisementPublisherStatusChangedEventArgs,
                >| {
                    if let Some(args) = args.as_ref() {
                        if let Ok(status) = args.Status() {
                            let _ = tx.send_if_modified(|s| {
                                if *s != status {
                                    info!("BLE Publisher status changed: {status:?}");
                                    *s = status;
                                    true
                                } else {
                                    false
                                }
                            });
                        }
                    }
                    Ok(())
                },
            );
            publisher.StatusChanged(&handler)?
        };
        publisher.Start()?;
        // Wait for the started state, otherwise error.
        let mut success = false;
        loop {
            if rx.changed().await.is_err() {
                break;
            }
            let new_state = *rx.borrow();
            match new_state {
                BluetoothLEAdvertisementPublisherStatus::Stopped
                | BluetoothLEAdvertisementPublisherStatus::Aborted => {
                    success = false;
                    break;
                }
                BluetoothLEAdvertisementPublisherStatus::Started => {
                    success = true;
                    break;
                }
                _ => {}
            }
        }
        if success {
            Ok(Box::new(AdvertiseHandleW { handle_token, publisher: self.publisher.clone() }))
        } else {
            Err(AdvertiseError::FailedToStart)
        }
    }

    fn set_extended_adv(
        publisher: &BluetoothLEAdvertisementPublisher,
        is_extended_adv: bool,
        capability: &Capabilities,
    ) -> Result<(), AdvertiseError> {
        if is_extended_adv && !capability.extended_adv_supported {
            warn!("This device does not support extended advertisement.");
            return Err(AdvertiseError::FeatureUnsupported);
        }
        // Whether to use extended adv property
        publisher.SetUseExtendedAdvertisement(is_extended_adv).map_err(AdvertiseError::from)?;
        Ok(())
    }

    fn set_data(
        publisher: &BluetoothLEAdvertisementPublisher,
        data: &HashMap<BleUuid, Vec<u8>>,
    ) -> Result<(), AdvertiseError> {
        let adv = publisher.Advertisement().map_err(AdvertiseError::from)?;
        for (uuid, data) in data {
            let writer = DataWriter::new().map_err(AdvertiseError::from)?;
            let u = match uuid {
                BleUuid::Uuid16(uuid) => uuid,
                BleUuid::Uuid32(_) => continue,
                BleUuid::Uuid128(_) => continue,
            };
            info!("BLE service UUID: {uuid}");
            writer.WriteUInt16(u16::from_le_bytes(*u)).map_err(AdvertiseError::from)?;
            writer.WriteBytes(data).map_err(AdvertiseError::from)?;
            let section = BluetoothLEAdvertisementDataSection::Create(
                BluetoothLEAdvertisementDataTypes::ServiceData16BitUuids()
                    .map_err(AdvertiseError::from)?,
                &writer.DetachBuffer().map_err(AdvertiseError::from)?,
            )
            .map_err(AdvertiseError::from)?;
            adv.DataSections()
                .map_err(AdvertiseError::from)?
                .Append(&section)
                .map_err(AdvertiseError::from)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::api::uuids::BleUuid::Uuid16;
    use windows::Storage::Streams::DataReader;

    #[ignore = "Doesn't work on Kokoro for some reason, maybe BT disabled?"]
    #[test]
    fn test_set_extended_adv_capabilities_true() {
        let publisher = BluetoothLEAdvertisementPublisher::new().unwrap();
        let capabilities = Capabilities { extended_adv_supported: true };
        let _ = Advertiser::set_extended_adv(&publisher, false, &capabilities);
        assert!(!publisher.UseExtendedAdvertisement().unwrap());
        let _ = Advertiser::set_extended_adv(&publisher, true, &capabilities);
        assert!(publisher.UseExtendedAdvertisement().unwrap());
    }

    #[ignore = "Doesn't work on Kokoro for some reason, maybe BT disabled?"]
    #[test]
    fn test_set_extended_adv_capabilities_false() {
        let publisher = BluetoothLEAdvertisementPublisher::new().unwrap();
        let capabilities = Capabilities { extended_adv_supported: false };
        let _ = Advertiser::set_extended_adv(&publisher, false, &capabilities);
        assert!(!publisher.UseExtendedAdvertisement().unwrap());
        let res = Advertiser::set_extended_adv(&publisher, true, &capabilities);
        assert!(res.is_err());
    }

    #[ignore = "Doesn't work on Kokoro for some reason, maybe BT disabled?"]
    #[test]
    fn test_set_data() {
        let my_uuid = Uuid16([0xaa, 0xbb]);
        let my_data: Vec<u8> = vec![0x11, 0x22, 0x33, 0x44, 0x55];
        let mut map: HashMap<BleUuid, Vec<u8>> = HashMap::new();
        let _ = map.insert(my_uuid, my_data.clone());
        let publisher = BluetoothLEAdvertisementPublisher::new().unwrap();
        let _ = Advertiser::set_data(&publisher, &map);
        let section = publisher.Advertisement().unwrap().DataSections().unwrap().GetAt(0).unwrap();
        assert_eq!(
            section.DataType().unwrap(),
            BluetoothLEAdvertisementDataTypes::ServiceData16BitUuids().unwrap()
        );
        let buf = section.Data().unwrap();
        let reader = DataReader::FromBuffer(&buf).unwrap();
        let uuid: [u8; 2] = reader.ReadUInt16().unwrap().to_le_bytes();
        let len = reader.UnconsumedBufferLength().unwrap() as usize;
        let mut value = vec![0; len];
        reader.ReadBytes(value.as_mut_slice()).unwrap();
        assert_eq!(uuid, [0xaa, 0xbb]);
        assert_eq!(value.clone(), my_data.clone());
    }
}
