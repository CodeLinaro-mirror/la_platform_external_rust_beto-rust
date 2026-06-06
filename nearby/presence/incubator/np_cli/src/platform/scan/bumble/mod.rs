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

use crate::scan::ServiceDataHandler;
use bumble::{
    adv,
    wrapper::{
        core::AdvertisementDataUnit,
        device::Device,
        hci::{packets::AddressType, Address},
        transport::Transport,
    },
};
use itertools::Itertools;
use np_adv::NP_SVC_UUID;
use owo_colors::{OwoColorize, Style};
use std::{
    collections,
    sync::{Arc, Mutex},
    time,
};

pub(crate) async fn bumble_decode_adv(
    transport: Transport,
    filter_duplicates: bool,
    expiry_duration: time::Duration,
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    let mut device = Device::with_hci(
        "Bumble",
        Address::new("F0:F1:F2:F3:F4:F5", AddressType::RandomDeviceAddress)?,
        transport.source()?,
        transport.sink()?,
    )?;

    // in practice, devices can send multiple advertisements from the same address, so we keep
    // track of a timestamp for each set of data
    let seen_advertisements = Arc::new(Mutex::new(collections::HashMap::<
        Vec<u8>,
        collections::HashMap<Vec<AdvertisementDataUnit>, time::Instant>,
    >::new()));

    let seen_adv_clone = seen_advertisements.clone();
    device.on_advertisement(move |_py, adv| {
        let rssi = adv.rssi()?;
        let data_units = adv.data()?.data_units()?;

        let mut reversed_uuid = NP_SVC_UUID;
        reversed_uuid.reverse();

        // don't show frames with no NP UUID
        if data_units
            .iter()
            .filter(|(code, data)| {
                *code == adv::CommonDataType::ServiceData16BitUuid.into()
                    && data.get(..2).map(|uuid| uuid == reversed_uuid).unwrap_or(false)
            })
            .count()
            == 0
        {
            return Ok(());
        }

        let addr = adv.address()?;

        let show_adv = if filter_duplicates {
            let addr_bytes = addr.as_le_bytes()?;

            let mut seen_adv_cache = seen_adv_clone.lock().unwrap();

            let advs_from_addr = seen_adv_cache.entry(addr_bytes).or_default();
            // we expect cache hits to be the norm, so we do a separate lookup to avoid cloning
            // on every lookup with entry()
            let show = if let Some(prev) = advs_from_addr.get_mut(&data_units) {
                let expired = prev.elapsed() > expiry_duration;
                *prev = time::Instant::now();
                expired
            } else {
                advs_from_addr.insert(data_units.clone(), time::Instant::now());
                true
            };

            // clean out anything we haven't seen in a while
            advs_from_addr.retain(|_, instant| instant.elapsed() <= expiry_duration);

            show
        } else {
            true
        };

        if !show_adv {
            return Ok(());
        }

        let addr_style =
            if adv.is_connectable()? { Style::new().yellow() } else { Style::new().red() };

        let (type_style, qualifier) = match adv.address()?.address_type()? {
            AddressType::PublicIdentityAddress | AddressType::PublicDeviceAddress => {
                (Style::new().cyan(), "")
            }
            _ => {
                if addr.is_static()? {
                    (Style::new().green(), "(static)")
                } else if addr.is_resolvable()? {
                    (Style::new().magenta(), "(resolvable)")
                } else {
                    (Style::new().default_color(), "")
                }
            }
        };

        // Only print bumble-level details if service_data_handler chooses to print
        let mut protocol_details_msg = String::new();
        protocol_details_msg.push_str(&format!(
            ">>> {} [{:?}] {qualifier}:\n  RSSI: {}\n",
            addr.as_hex()?.style(addr_style),
            addr.address_type()?.style(type_style),
            rssi,
        ));

        data_units.iter().for_each(|(code, data)| {
            let matching = adv::CommonDataType::for_type_code(*code).collect::<Vec<_>>();
            let code_str = if matching.is_empty() {
                format!("0x{}", hex::encode_upper([(*code).into()]))
            } else {
                matching.iter().map(|t| format!("{t}")).join(" / ").blue().to_string()
            };

            // use the first matching type's formatted data, if any
            let data_str = matching
                .iter()
                .filter_map(|t| {
                    t.format_data(data).map(|formatted| {
                        format!(
                            "{} {}",
                            formatted,
                            format!("(raw: 0x{})", hex::encode_upper(data)).dimmed()
                        )
                    })
                })
                .next()
                .unwrap_or_else(|| format!("0x{}", hex::encode_upper(data)));

            protocol_details_msg.push_str(&format!("  [{code_str}]: {data_str}\n"));

            if *code == adv::CommonDataType::ServiceData16BitUuid.into()
                && data.get(..2).map(|uuid| uuid == reversed_uuid).unwrap_or(false)
            {
                service_data_handler.on_np_data(&protocol_details_msg, &data[2..])
            }
        });

        Ok(())
    })?;

    device.power_on().await?;
    device.start_scanning(false).await?;

    // wait until user kills the process
    tokio::signal::ctrl_c().await?;

    Ok(())
}
