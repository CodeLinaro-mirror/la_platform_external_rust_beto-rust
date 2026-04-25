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

use bluer::adv;
use std::collections::HashMap;
use std::convert::Infallible;

use crate::platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser};
use crate::util::uuid::BleUuid;

pub(crate) struct LinuxBleAdvertiser {
    adapter: bluer::Adapter,
}

impl From<bluer::Adapter> for LinuxBleAdvertiser {
    fn from(adapter: bluer::Adapter) -> Self {
        Self { adapter }
    }
}

#[derive(Debug)]
pub(crate) struct LinuxAdvertisement {
    adv: adv::Advertisement,
}

impl Default for LinuxAdvertisement {
    fn default() -> Self {
        Self {
            adv: adv::Advertisement {
                // TODO: investigate if we need this
                // discoverable : Some(true),
                // default type, but let's make it clear to the reader
                advertisement_type: adv::Type::Peripheral,
                ..Default::default()
            },
        }
    }
}

impl BleAdvertisement for LinuxAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        self.adv.service_data = data.into_iter().map(|(k, v)| (k.to_uuid(), v)).collect();
    }
    fn set_extended(&mut self, extended: bool) {
        self.adv.secondary_channel =
            if extended { Some(adv::SecondaryChannel::Coded) } else { None };
    }
}

pub(crate) struct LinuxAdvertisementHandle {
    handle: adv::AdvertisementHandle,
}

impl BleAdvertisementHandle for LinuxAdvertisementHandle {
    type StopError = Infallible;
    /// bluer disables advertising via drop, but it takes effect via asynchronously
    /// notifying a waiting future, so callers should wait a bit (1 second?) to hopefully give
    /// the relevant schedulers time to actually run the necessary code.
    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        drop(self.handle);
        Ok(())
    }
}

impl BleAdvertiser for LinuxBleAdvertiser {
    type Advertisement = LinuxAdvertisement;
    type AdvertisementHandle = LinuxAdvertisementHandle;
    type AdvertisementError = bluer::Error;

    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        self.adapter.advertise(adv.adv).await.map(|handle| LinuxAdvertisementHandle { handle })
    }
}
