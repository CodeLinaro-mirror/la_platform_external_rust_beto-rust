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

use crate::{
    scan::ServiceDataHandler,
    util::{self, uuid::BleUuid},
};
use np_adv::NP_SVC_UUID;
use std::future;
use windows::{
    Devices::Bluetooth::Advertisement::{
        BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementWatcherStoppedEventArgs, BluetoothLEScanningMode,
    },
    Foundation::TypedEventHandler,
    Storage::Streams::DataReader,
};

const NP_UUID: uuid::Uuid =
    util::uuid::expand_shortest_uuid(&u16::from_be_bytes(NP_SVC_UUID).to_le_bytes());

pub(crate) async fn win_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    let received_handler = TypedEventHandler::new(
        move |watcher: &Option<BluetoothLEAdvertisementWatcher>,
              event_args: &Option<BluetoothLEAdvertisementReceivedEventArgs>| {
            if watcher.is_some() {
                if let Some(event_args) = event_args {
                    let adv = event_args.Advertisement()?;
                    let data_sections = adv.DataSections()?;
                    for data in data_sections {
                        let buf = data.Data()?;
                        let reader = DataReader::FromBuffer(&buf)?;
                        let uuid = match data.DataType()? {
                            0x16 => Some(
                                BleUuid::Uuid16(reader.ReadUInt16().unwrap().to_be_bytes())
                                    .to_uuid(),
                            ),
                            0x20 => Some(
                                BleUuid::Uuid32(reader.ReadUInt32().unwrap().to_be_bytes())
                                    .to_uuid(),
                            ),
                            0x21 => {
                                let mut uuid = [0u8; 16];
                                reader.ReadBytes(&mut uuid)?;
                                Some(BleUuid::Uuid128(uuid).to_uuid())
                            }
                            _ => None,
                        };
                        let len = reader.UnconsumedBufferLength()? as usize;
                        let mut value = vec![0; len];
                        reader.ReadBytes(value.as_mut_slice())?;
                        if let Some(svc_uuid) = uuid {
                            if svc_uuid == NP_UUID {
                                service_data_handler.on_np_data("", &value);
                            }
                        }
                    }
                }
            }
            Ok(())
        },
    );
    let stopped_handler = TypedEventHandler::new(
        move |_watcher, _event_args: &Option<BluetoothLEAdvertisementWatcherStoppedEventArgs>| {
            // no-op for now
            Ok(())
        },
    );
    let watcher = BluetoothLEAdvertisementWatcher::new()?;
    watcher.SetScanningMode(BluetoothLEScanningMode::Active)?;
    watcher.SetAllowExtendedAdvertisements(true)?;
    watcher.Received(&received_handler)?;
    watcher.Stopped(&stopped_handler)?;
    watcher.Start()?;
    // Run forever
    future::pending::<()>().await;
    unreachable!()
}
