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

use np_adv::NP_SVC_UUID;
use np_yaml::serialization::SerializedAdvertisement;
use std::{thread, time};

#[cfg(feature = "bumble")]
use bumble::wrapper::hci::{packets::AddressType, Address};

use crate::platform::broadcast::adb_proxy::AdbProxyAdvertiser;
#[cfg(feature = "bumble")]
use crate::platform::broadcast::bumble::BumbleDeviceConfig;
use crate::{
    platform::broadcast::{
        adb_proxy::AdbProxySource, host_ble_advertiser, host_np_advertisement_strategy,
        BleAdvertisement, BleAdvertisementHandle, BleAdvertiser,
    },
    util::uuid::BleUuid,
};

#[allow(unused_imports)]
#[allow(dead_code)]
mod tests;

/// A wrapper around a [BleAdvertiser] that also includes an advertisement strategy
pub(crate) struct NpAdvertiser<B: BleAdvertiser> {
    ble_advertiser: B,
    strategy: NpAdvertisementStrategy,
}

impl<B: BleAdvertiser> NpAdvertiser<B> {
    /// Broadcasts the provided advertisement using its internal [BleAdvertiser], loading broadcast
    /// contents differently depending on the [NpAdvertisementStrategy]
    async fn advertise(
        &mut self,
        np_adv: SerializedAdvertisement,
    ) -> Result<NpAdvertisementHandle<B::AdvertisementHandle>, anyhow::Error> {
        match self.strategy {
            NpAdvertisementStrategy::ServiceData => {
                let mut ble_adv = B::Advertisement::default();
                ble_adv.set_extended(np_adv.is_extended());
                ble_adv.set_svc_data(
                    vec![(BleUuid::Uuid16(NP_SVC_UUID), np_adv.into_payload())]
                        .into_iter()
                        .collect(),
                );

                Ok(self.ble_advertiser.advertise(ble_adv).await?.into())
            }
        }
    }
}

/// A wrapper around [BleAdvertisementHandle], used to stop an advertisement initiated by
/// [NpAdvertiser]
struct NpAdvertisementHandle<H: BleAdvertisementHandle> {
    handle: H,
}

impl<H: BleAdvertisementHandle> NpAdvertisementHandle<H> {
    /// Stops an advertisement initiated by [NpAdvertiser], consuming self
    async fn stop_advertising(self) -> Result<(), H::StopError> {
        self.handle.stop_advertising().await
    }
}

impl<H: BleAdvertisementHandle> From<H> for NpAdvertisementHandle<H> {
    fn from(handle: H) -> Self {
        Self { handle }
    }
}

/// Defines a strategy to be used for broadcasting a [SerializedAdvertisement]. Not all platforms may
/// support setting service data in a ble advertisement, and so Nearby Presence may need the
/// flexibility for alternative forms of advertisement packaging.
pub(crate) enum NpAdvertisementStrategy {
    ServiceData,
}

pub(crate) async fn adb_proxy_broadcast(
    proxy_source: AdbProxySource,
    np_advertisement: SerializedAdvertisement,
) -> Result<(), anyhow::Error> {
    let np_advertiser = NpAdvertiser::<AdbProxyAdvertiser> {
        ble_advertiser: proxy_source.into(),
        strategy: NpAdvertisementStrategy::ServiceData,
    };

    do_broadcast(np_advertiser, np_advertisement).await
}

pub(crate) async fn host_broadcast(
    np_advertisement: SerializedAdvertisement,
) -> Result<(), anyhow::Error> {
    let np_advertiser = NpAdvertiser {
        ble_advertiser: host_ble_advertiser().await?,
        strategy: host_np_advertisement_strategy(),
    };

    do_broadcast(np_advertiser, np_advertisement).await
}

#[cfg(feature = "bumble")]
pub(crate) async fn bumble_broadcast(
    transport: &str,
    device_config: &BumbleDeviceConfig,
    np_advertisement: SerializedAdvertisement,
) -> Result<(), anyhow::Error> {
    let transport = bumble::wrapper::transport::Transport::open(transport).await?;
    let device = match device_config {
        BumbleDeviceConfig::Json(config_path) => {
            bumble::wrapper::device::Device::from_config_file_with_hci(
                config_path,
                transport.source()?,
                transport.sink()?,
            )
        }
        BumbleDeviceConfig::NameAndAddress { name, address } => {
            bumble::wrapper::device::Device::with_hci(
                name,
                Address::new(address, AddressType::RandomDeviceAddress)?,
                transport.source()?,
                transport.sink()?,
            )
        }
    }?;

    let np_advertiser = NpAdvertiser {
        ble_advertiser: crate::platform::broadcast::bumble::BumbleAdvertiser::new(device),
        strategy: NpAdvertisementStrategy::ServiceData,
    };

    do_broadcast(np_advertiser, np_advertisement).await
}

async fn do_broadcast<B: BleAdvertiser>(
    mut advertiser: NpAdvertiser<B>,
    advertisement: SerializedAdvertisement,
) -> Result<(), anyhow::Error> {
    //TODO: Need to support both legacy and extended advs for _all_ backends

    println!("Advertisement: {:X?}", &advertisement);

    let handle = advertiser.advertise(advertisement).await?;

    tokio::signal::ctrl_c().await?;

    println!("Removing advertisement");
    handle.stop_advertising().await?;

    // bluer unregisters via dropping asynchronously, which is super goofy, so we wait a while
    // to hopefully allow it to finish removing the advertisement.
    // Might as well show a nice progress bar while we wait though!
    let count = 100;
    let mut pb = pbr::ProgressBar::new(count);
    pb.format("▶██ ✅️");
    pb.show_counter = false;
    pb.show_percent = false;
    pb.show_speed = false;
    pb.show_time_left = false;
    for _ in 0..count {
        pb.inc();
        thread::sleep(time::Duration::from_millis(10));
    }
    pb.finish_print("done️");
    Ok(())
}
