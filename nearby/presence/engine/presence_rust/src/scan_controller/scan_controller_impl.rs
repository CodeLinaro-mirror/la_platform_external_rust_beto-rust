// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::fused_discovery_engine::device_state::{
    ConnectivityInfo, DeviceId, DiscoveredDeviceInfo, UwbConnectivityCapability,
};
use crate::fused_discovery_engine::discovery_engine_request::NearbyMedium;
use crate::scan_controller::adv_decoder::AdvDecoder;
use crate::scan_controller::decode_error::AdvDecodeError;
use crate::scan_controller::discovery_credential::DiscoveryCredential;
use crate::scan_controller::{DiscoveryEvent, ScanController, ScanControllerCallback, ScanOptions};
use crate::scan_provider::{
    Connectable, Discovered, ScanCallback, ScanEvent, ScanId, ScanProvider,
};
use event_loop::{EventLoop, EventProcessor, ProcessOutput};
use log::error;
use rand::random;
use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::future::Future;

const DEVICE_ID_LENGTH: usize = 8;

#[derive(Debug)]
pub(crate) enum ControllerEvent {
    Options(ScanOptions),
    Credentials(Vec<DiscoveryCredential>),
    Event(ScanEvent),
    Provider((NearbyMedium, Box<dyn ScanProvider>)),
}

impl Debug for dyn ScanProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanProvider").finish()
    }
}

#[derive(Clone)]
pub(crate) struct ScanControllerImpl {
    event_processor: EventLoop<ScanControllerProcessor>,
}

impl ScanController for ScanControllerImpl {
    fn new(callback: Box<dyn ScanControllerCallback>) -> Self {
        Self { event_processor: EventLoop::new(ScanControllerProcessor::new(callback)) }
    }

    fn add_provider(&self, medium: NearbyMedium, provider: Box<dyn ScanProvider>) {
        self.event_processor.post(ControllerEvent::Provider((medium, provider)));
    }

    fn update_scan(&self, scan_options: ScanOptions) {
        self.event_processor.post(ControllerEvent::Options(scan_options));
    }

    fn update_credentials(&self, credentials: Vec<DiscoveryCredential>) {
        self.event_processor.post(ControllerEvent::Credentials(credentials));
    }
}

impl ScanCallback for ScanControllerImpl {
    fn on_scan_event(&self, event: ScanEvent) {
        self.event_processor.post(ControllerEvent::Event(event));
    }
}

pub(crate) struct ScanControllerProcessor {
    callback: Box<dyn ScanControllerCallback>,
    scan_providers: HashMap<NearbyMedium, Box<dyn ScanProvider>>,

    adv_decoder: AdvDecoder,

    undecrypted_events: HashSet<Discovered>,
    decoded_device_ids: HashMap<DeviceId, (ScanId, NearbyMedium)>,
}

impl EventProcessor for ScanControllerProcessor {
    type Event = ControllerEvent;

    async fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> ProcessOutput {
        match event.await {
            None => ProcessOutput::Stop,
            Some(ControllerEvent::Options(scan_options)) => {
                self.update_scan(scan_options);
                ProcessOutput::Continue
            }
            Some(ControllerEvent::Credentials(credentials)) => {
                self.update_credentials(credentials);
                ProcessOutput::Continue
            }

            Some(ControllerEvent::Event(scan_event)) => {
                self.on_scan_provider_event(scan_event);
                ProcessOutput::Continue
            }
            Some(ControllerEvent::Provider((medium, scan_provider))) => {
                self.add_provider(medium, scan_provider);
                ProcessOutput::Continue
            }
        }
    }
}

impl ScanControllerProcessor {
    pub fn new(callback: Box<dyn ScanControllerCallback>) -> Self {
        Self {
            callback,
            scan_providers: HashMap::new(),
            adv_decoder: AdvDecoder::default(),
            undecrypted_events: HashSet::new(),
            decoded_device_ids: HashMap::new(),
        }
    }

    fn update_scan(&mut self, scan_options: ScanOptions) {
        if let Some(provider) = self.scan_providers.get(&NearbyMedium::Ble) {
            provider.update(scan_options.priority);
        }
    }

    fn update_credentials(&mut self, credentials: Vec<DiscoveryCredential>) {
        self.adv_decoder.update_credentials(credentials);
    }

    fn on_scan_provider_event(&mut self, event: ScanEvent) {
        match event {
            ScanEvent::Discovered(discovered) => {
                self.on_discovered(discovered);
            }
            ScanEvent::Lost(lost) => {
                self.on_lost(lost);
            }
            ScanEvent::RangingReport => {}
        }
    }

    fn add_provider(&mut self, medium: NearbyMedium, provider: Box<dyn ScanProvider>) {
        let _ = self.scan_providers.insert(medium, provider);
    }

    pub(crate) fn on_discovered(&mut self, discovered: Discovered) {
        match self.adv_decoder.decode(&discovered.advertisement_contents) {
            Ok(infos) => {
                for info in infos {
                    let discovery_event = self.on_decoded(&discovered, info);
                    if let Some(discovery_event) = discovery_event {
                        self.callback.on_scan_controller_event(discovery_event);
                    }
                }
            }
            Err(err) => match err {
                AdvDecodeError::NoMatchingCredentials => {
                    let _ = self.undecrypted_events.insert(discovered);
                }
                _ => {
                    error!("Presence decode error: {err:?}");
                }
            },
        }
    }

    fn on_decoded(
        &mut self,
        discovered: &Discovered,
        mut info: DiscoveredDeviceInfo,
    ) -> Option<DiscoveryEvent> {
        // Add Non-advertisement data into `DiscoveredDeviceInfo`.
        info.presence_medium = discovered.medium;
        info.connectivity_info =
            Self::get_connectivity_info_list(&Vec::new(), discovered.connectable);
        info.endpoint_info.peripheral_id = discovered.peripheral_id.clone();

        if info.uwb_connectivity_capability == UwbConnectivityCapability::Unknown {
            info.uwb_connectivity_capability =
                Self::get_uwb_connectivity_capability(discovered.connectable);
        }
        if let Some(device_id) = Self::get_device_id(&info.decrypted_metadata) {
            if self
                .decoded_device_ids
                .insert(device_id, (discovered.scan_id, discovered.medium))
                .is_none()
            {
                Some(DiscoveryEvent::Discovered(device_id, info))
            } else {
                Some(DiscoveryEvent::Updated(device_id, info))
            }
        } else {
            error!("Failed to get Device ID.");
            None
        }
    }

    fn on_lost(&mut self, lost_scan_id: ScanId) {
        let lost_device_ids: Vec<_> = self
            .decoded_device_ids
            .iter()
            .filter_map(
                |(device_id, (scan_id, _))| {
                    if *scan_id == lost_scan_id {
                        Some(*device_id)
                    } else {
                        None
                    }
                },
            )
            .collect();
        for device_id in lost_device_ids {
            let _ = self.decoded_device_ids.remove(&device_id);
            self.callback.on_scan_controller_event(DiscoveryEvent::Lost(device_id));
        }
    }

    /// Return an ID to uniquely identify the discovered device.
    /// Return None if the decrypted metadata fails to parse.
    fn get_device_id(_decrypted_metadata: &[u8]) -> Option<DeviceId> {
        // TODO: Only support plaintext with the public identity now.
        // Support encrypted advertisements with private identity will be provided by the
        // Identity Provider when ready.
        Some(random())
    }

    fn get_connectivity_info_list(
        _connectivity_info_bytes: &[u8],
        _connectable: Connectable,
    ) -> Vec<ConnectivityInfo> {
        Vec::new()
    }

    fn get_uwb_connectivity_capability(_connectable: Connectable) -> UwbConnectivityCapability {
        UwbConnectivityCapability::NotSupported
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod scan_controller_impl_tests;
