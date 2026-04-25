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

use std::{collections, error, fmt};

use crate::util::uuid::BleUuid;

#[cfg(target_os = "linux")]
use linux::LinuxBleAdvertiser;

#[cfg(target_os = "macos")]
use macos::MacOsBleAdvertiser;

use crate::broadcast::NpAdvertisementStrategy;
#[cfg(target_os = "windows")]
use crate::platform::broadcast::windows::WindowsBleAdvertiser;

pub(crate) mod adb_proxy;
#[cfg(feature = "bumble")]
pub(crate) mod bumble;

#[cfg(target_os = "linux")]
pub(crate) mod linux;

#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[allow(unused)]
pub(crate) mod macos;

#[cfg(target_os = "windows")]
#[allow(dead_code)]
#[allow(unused)]
pub(crate) mod windows;

/// Platform abstraction for BLE advertising
pub(crate) trait BleAdvertiser {
    type Advertisement: BleAdvertisement;
    type AdvertisementHandle: BleAdvertisementHandle;
    // not exactly clear from compile errors why 'static is needed
    type AdvertisementError: error::Error + Send + Sync + 'static;

    /// Start broadcasting the provided advertisement.
    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError>;
}

/// Data to be advertised
pub(crate) trait BleAdvertisement: Default + fmt::Debug {
    /// Set the service data for the advertisement
    fn set_svc_data(&mut self, data: collections::HashMap<BleUuid, Vec<u8>>);

    /// Set whether the advertisement should be a "legacy"
    /// advertisement (BT <5.0-compatible, no secondary advertising channels),
    /// or an "extended" advertisement (BT 5.0 and up, uses secondary channels).
    fn set_extended(&mut self, extended: bool);
}

/// A handle for an active advertisement
pub(crate) trait BleAdvertisementHandle {
    type StopError: error::Error + Send + Sync + 'static;
    /// Stop advertising the advertisement this handle was created for.
    ///
    /// Depending on the platform this may or may not take effect immediately.
    async fn stop_advertising(self) -> Result<(), Self::StopError>;
}

/// Create an advertiser for the host
#[cfg(target_os = "linux")]
pub(crate) async fn host_ble_advertiser() -> Result<LinuxBleAdvertiser, anyhow::Error> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    adapter.set_powered(true).await?;
    Ok(adapter.into())
}

#[cfg(target_os = "linux")]
pub(crate) fn host_np_advertisement_strategy() -> NpAdvertisementStrategy {
    NpAdvertisementStrategy::ServiceData
}

// TODO macos host_ble_advertiser()
#[cfg(target_os = "macos")]
pub(crate) async fn host_ble_advertiser() -> Result<MacOsBleAdvertiser, anyhow::Error> {
    todo!()
}

#[cfg(target_os = "macos")]
pub(crate) fn host_np_advertisement_strategy() -> NpAdvertisementStrategy {
    todo!()
}

#[cfg(target_os = "windows")]
pub(crate) async fn host_ble_advertiser() -> Result<WindowsBleAdvertiser, anyhow::Error> {
    // TODO: await adapter availability
    Ok(WindowsBleAdvertiser {})
}

#[cfg(target_os = "windows")]
pub(crate) fn host_np_advertisement_strategy() -> NpAdvertisementStrategy {
    NpAdvertisementStrategy::ServiceData
}
