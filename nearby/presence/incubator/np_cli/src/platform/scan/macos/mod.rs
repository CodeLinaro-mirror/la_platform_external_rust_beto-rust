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
use anyhow::anyhow;
use core_bluetooth::{central::*, uuid::Uuid, *};
use log::info;

pub(crate) fn corebt_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    info!("Scanning for NP BT advertisements...");
    let (central, receiver) = CentralManager::new();
    let uuid = Uuid::from_slice(&np_adv::NP_SVC_UUID);

    let handle_event = |event| {
        match event {
            CentralEvent::ManagerStateChanged { new_state } => {
                match new_state {
                    // Must be in PoweredOn state
                    ManagerState::PoweredOn => {
                        info!("State is PoweredOn");
                        let mut options = ScanOptions::default();
                        options = options.include_services(&[uuid]);
                        central.scan_with_options(options);
                    }
                    _ => panic!("no bluetooth available"),
                }
            }
            CentralEvent::PeripheralDiscovered { peripheral: _, advertisement_data, .. } => {
                let service_data = advertisement_data.service_data();
                let data = service_data
                    .get(uuid)
                    .ok_or_else(|| anyhow!("Couldn't find NP svc UUID"))
                    .unwrap();
                service_data_handler.on_np_data("", data);
            }
            _ => {}
        }
    };

    while let Ok(event) = receiver.recv() {
        handle_event(event);
    }

    Err(anyhow!("Error receiving bt adv"))
}
