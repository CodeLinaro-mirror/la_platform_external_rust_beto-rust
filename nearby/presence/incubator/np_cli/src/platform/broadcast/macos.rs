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

use np_adv::DeserializedAdvertisement;
use std::{
    collections::HashMap,
    convert::Infallible,
    fmt::{Debug, Display, Formatter},
};

use crate::platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser};
use crate::util::uuid::BleUuid;

//TODO: implement this file

pub(crate) struct MacOsBleAdvertiser {}

#[derive(Debug)]
pub(crate) struct MacOsAdvertisement {}

pub(crate) struct MacOsAdvertisementHandle {}

#[derive(Debug)]
pub(crate) struct MacOsAdvertisementError {}

impl Default for MacOsAdvertisement {
    fn default() -> Self {
        todo!()
    }
}

impl BleAdvertisement for MacOsAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        todo!()
    }
    fn set_extended(&mut self, extended: bool) {
        todo!()
    }
}

impl BleAdvertisementHandle for MacOsAdvertisementHandle {
    type StopError = Infallible;

    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        todo!()
    }
}

impl Display for MacOsAdvertisementError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        todo!()
    }
}

impl std::error::Error for MacOsAdvertisementError {}

impl BleAdvertiser for MacOsBleAdvertiser {
    type Advertisement = MacOsAdvertisement;
    type AdvertisementHandle = MacOsAdvertisementHandle;
    type AdvertisementError = MacOsAdvertisementError;

    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        todo!()
    }
}
