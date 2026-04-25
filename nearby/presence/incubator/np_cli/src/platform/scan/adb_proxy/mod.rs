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

use crate::{platform::broadcast::adb_proxy::*, scan::ServiceDataHandler, util::uuid::BleUuid};
use base64::engine::{general_purpose, Engine};
use log::info;
use np_adv::NP_SVC_UUID;
use std::{collections::HashSet, process::Command};

const NP_UUID: BleUuid = BleUuid::Uuid16(NP_SVC_UUID);
const CALL_FREQUENCY_MILLIS: usize = 1000;

// TODO: abstract out the guts of the scanning ops, really weird
// how it currently defers to os-per-os logic
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct AdvPayload {
    payload: Vec<u8>,
}
impl AdvPayload {
    fn as_slice(&self) -> &[u8] {
        &self.payload
    }
}
impl From<Vec<u8>> for AdvPayload {
    fn from(payload: Vec<u8>) -> Self {
        Self { payload }
    }
}
pub(crate) struct ReceivedAdvPayloads {
    received: HashSet<AdvPayload>,
}

impl ReceivedAdvPayloads {
    pub fn new() -> Self {
        let received = HashSet::new();
        Self { received }
    }
    pub fn check_newly_received(&mut self, adv_payload: &AdvPayload) -> bool {
        if self.received.contains(adv_payload) {
            false
        } else {
            self.received.insert(adv_payload.clone());
            true
        }
    }
}

fn read_adv_payloads(device_serial: &str) -> Result<Vec<AdvPayload>, anyhow::Error> {
    let output = Command::new("android_bluetooth_proxy.py")
        .arg("scan")
        .arg(device_serial)
        .arg(NP_UUID.to_uuid().to_string())
        .arg(CALL_FREQUENCY_MILLIS.to_string())
        .output()?;
    if output.status.success() {
        let base64_advs = std::str::from_utf8(&output.stdout)?;
        let mut decoded_advs: Vec<AdvPayload> = Vec::new();
        for base64_adv in base64_advs.lines() {
            let decoded_adv = general_purpose::STANDARD.decode(base64_adv)?;
            decoded_advs.push(AdvPayload::from(decoded_adv));
        }
        Ok(decoded_advs)
    } else {
        let error_text = std::str::from_utf8(&output.stderr)?;
        let error_text = error_text.to_string();
        Err(ProxyProcessFailure { error_text }.into())
    }
}

pub(crate) fn adb_proxy_adv_scan(
    details: AdbProxySource,
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    check_proxy_in_path()?;
    let device_serial = &details.device_serial;
    let mut first_scan_not_yet_reported = true;
    let mut received_adv_payloads = ReceivedAdvPayloads::new();
    loop {
        let adv_payloads = read_adv_payloads(device_serial)?;
        if first_scan_not_yet_reported {
            info!("Successfully started scanning");
            first_scan_not_yet_reported = false;
        }
        for adv_payload in adv_payloads {
            if !received_adv_payloads.check_newly_received(&adv_payload) {
                continue;
            }
            service_data_handler.on_np_data("", adv_payload.as_slice());
        }
    }
}
