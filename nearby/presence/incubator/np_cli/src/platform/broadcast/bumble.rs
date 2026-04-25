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
    platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser},
    util::uuid::BleUuid,
};
use anyhow::anyhow;
use bumble::{
    adv::{AdvertisementDataBuilder, CommonDataType},
    wrapper::{device, pyo3},
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(crate) struct BumbleAdvertiser {
    device: Arc<Mutex<device::Device>>,
}

impl BumbleAdvertiser {
    pub(crate) fn new(device: device::Device) -> Self {
        Self { device: Arc::new(Mutex::new(device)) }
    }
}

impl BleAdvertiser for BumbleAdvertiser {
    type Advertisement = BumbleAdvertisement;
    type AdvertisementHandle = BumbleAdvertisementHandle;
    type AdvertisementError = BumbleAdvertisementError;

    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        let mut adv_data = AdvertisementDataBuilder::new();

        for (svc_uuid, svc_data) in adv.svc_data.into_iter() {
            let (data_type, mut payload) = match svc_uuid {
                BleUuid::Uuid16(b) => (CommonDataType::ServiceData16BitUuid, b.to_vec()),
                BleUuid::Uuid32(b) => (CommonDataType::ServiceData32BitUuid, b.to_vec()),
                BleUuid::Uuid128(b) => (CommonDataType::ServiceData128BitUuid, b.to_vec()),
            };
            // convert big endian UUID bytes to little endian before data is appended
            payload.reverse();
            // append the data for that svc uuid
            payload.extend_from_slice(&svc_data);

            adv_data.append(data_type, &payload).map_err(|e| anyhow!(e))?;
        }

        let mut device = self.device.lock().await;
        device.power_on().await?;
        if adv.extended {
            device.start_advertising_extended(adv_data).await?;
        } else {
            device.set_advertising_data(adv_data)?;
            device.start_advertising(true).await?;
        }

        Ok(BumbleAdvertisementHandle { device: self.device.clone() })
    }
}

#[derive(Debug, Default)]
pub(crate) struct BumbleAdvertisement {
    svc_data: HashMap<BleUuid, Vec<u8>>,
    extended: bool,
}

impl BleAdvertisement for BumbleAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        self.svc_data = data;
    }

    fn set_extended(&mut self, extended: bool) {
        self.extended = extended
    }
}

pub(crate) struct BumbleAdvertisementHandle {
    device: Arc<Mutex<device::Device>>,
}

impl BleAdvertisementHandle for BumbleAdvertisementHandle {
    type StopError = pyo3::PyErr;
    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        self.device.lock().await.stop_advertising().await
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BumbleAdvertisementError {
    #[error("error: {0}")]
    Wrapped(anyhow::Error),
}

impl From<pyo3::PyErr> for BumbleAdvertisementError {
    fn from(value: pyo3::PyErr) -> Self {
        BumbleAdvertisementError::Wrapped(value.into())
    }
}

impl From<anyhow::Error> for BumbleAdvertisementError {
    fn from(value: anyhow::Error) -> Self {
        Self::Wrapped(value)
    }
}

pub(crate) enum BumbleDeviceConfig {
    Json(std::path::PathBuf),
    NameAndAddress { name: String, address: String },
}
