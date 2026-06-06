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

use log::warn;
use np_adv::DeserializedAdvertisement;
use std::{
    collections::HashMap,
    error::Error,
    fmt::{Debug, Display, Formatter},
};
use uuid::Uuid;
use windows::{
    core::HSTRING,
    Devices::Bluetooth::{
        Advertisement::{
            BluetoothLEAdvertisement, BluetoothLEAdvertisementDataSection,
            BluetoothLEAdvertisementDataTypes, BluetoothLEAdvertisementFlags,
            BluetoothLEAdvertisementPublisher,
        },
        BluetoothAdapter,
    },
    Foundation::IReference,
    Storage::Streams::DataWriter,
};

use crate::platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser};
use crate::util::uuid::BleUuid;

pub(crate) struct WindowsBleAdvertiser {}

#[derive(Debug)]
pub(crate) struct WindowsAdvertisement {
    extended: bool,
    advertisement: BluetoothLEAdvertisement,
}

pub(crate) struct WindowsAdvertisementHandle {
    handle: BluetoothLEAdvertisementPublisher,
}

impl Default for WindowsAdvertisement {
    fn default() -> Self {
        let advertisement = BluetoothLEAdvertisement::new().unwrap();
        Self { extended: false, advertisement }
    }
}

impl BleAdvertisement for WindowsAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        for (uuid, bytes) in data {
            let writer = DataWriter::new().unwrap();
            let uuid16 = match uuid {
                BleUuid::Uuid16(uuid) => uuid,
                BleUuid::Uuid32(_) | BleUuid::Uuid128(_) => {
                    warn!("Ignoring uuid: {:?}", uuid.to_uuid());
                    continue;
                }
            };
            writer.WriteUInt16(u16::from_be_bytes(uuid16)).unwrap();
            writer.WriteBytes(&bytes).unwrap();
            let section = BluetoothLEAdvertisementDataSection::Create(
                BluetoothLEAdvertisementDataTypes::ServiceData16BitUuids().unwrap(),
                &writer.DetachBuffer().unwrap(),
            )
            .unwrap();
            // may or may not work
            self.advertisement.DataSections().unwrap().Append(&section).unwrap();
        }
    }
    fn set_extended(&mut self, extended: bool) {
        self.extended = extended;
    }
}

impl BleAdvertisementHandle for WindowsAdvertisementHandle {
    type StopError = windows::core::Error;

    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        self.handle.Stop()
    }
}

impl BleAdvertiser for WindowsBleAdvertiser {
    type Advertisement = WindowsAdvertisement;
    type AdvertisementHandle = WindowsAdvertisementHandle;
    type AdvertisementError = windows::core::Error;

    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        assert!(BluetoothAdapter::GetDefaultAsync()?.await?.IsLowEnergySupported()?);
        let handle = BluetoothLEAdvertisementPublisher::Create(&adv.advertisement)?;
        handle.SetUseExtendedAdvertisement(adv.extended)?;
        let publisher = WindowsAdvertisementHandle { handle };
        publisher.handle.Start()?;
        Ok(publisher)
    }
}
