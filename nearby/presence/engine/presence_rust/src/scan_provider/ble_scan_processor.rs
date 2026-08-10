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

use crate::fused_discovery_engine::discovery_engine_request::Priority;
use crate::scan_provider::{ScanCallback, ScanEvent, ScanId};
use ble::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use ble::api::{BleResult, ScanError, ScanFilter, ScanHandle, ScanRequest};
use ble::Ble;
use event_loop::{EventProcessor, ProcessOutput};
use log::{error, info};
use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use tokio::select;
use tokio::sync::mpsc::UnboundedReceiver;

const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);

#[derive(Debug)]
pub(crate) enum ControlEvent {
    Update(Priority),
}
pub(crate) struct BleScanProcessor {
    ble: Ble,
    data_receiver: DataEventReceiver,
    scan_callback: Box<dyn ScanCallback>,
}

impl EventProcessor for BleScanProcessor {
    type Event = ControlEvent;

    async fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> ProcessOutput {
        select! {
             control_event = event => {
                 self.process_control_event(control_event).await
             }
             // Data events are available only after the Ble is updated by [`ControlEvent::Update`].
             data_event = self.data_receiver.next(), if self.data_receiver.is_available() => {
                 self.process_data_event(data_event)
             }
        }
    }
}

impl BleScanProcessor {
    pub(crate) fn new(ble: Ble, scan_callback: impl ScanCallback) -> Self {
        Self {
            ble,
            data_receiver: DataEventReceiver::new(),
            scan_callback: Box::new(scan_callback),
        }
    }
    async fn process_control_event(
        &mut self,
        control_event: Option<ControlEvent>,
    ) -> ProcessOutput {
        match control_event {
            None => ProcessOutput::Stop,
            Some(ControlEvent::Update(priority)) => self.update(priority).await,
        }
    }
    async fn update(&mut self, priority: Priority) -> ProcessOutput {
        let scan_filter = ScanFilter {
            uuid: TypedBleUuid { uuid: PRESENCE_UUID, uuid_type: BleUuidType::ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let request = ScanRequest { scan_filter, scan_priority: priority.into() };
        match self.ble.start_scan(request).await {
            Ok(mut handle) => {
                if let Ok(receiver) = handle.events() {
                    self.data_receiver.reset(handle, receiver);
                }
            }
            Err(error) => {
                error!("Failed to start/update scan with error: {error}")
            }
        }
        ProcessOutput::Continue
    }

    fn process_data_event(&mut self, data_event: Option<BleResult>) -> ProcessOutput {
        if let Some(result) = data_event {
            info!("Data received: {result:?}");

            if let Some(advertisement_contents) = result.data.get(&PRESENCE_UUID) {
                let discovered = crate::scan_provider::Discovered {
                    scan_id: (&result).into(),
                    peripheral_id: result.identifier.as_bytes(),
                    advertisement_contents: advertisement_contents.clone(),
                    ..Default::default()
                };
                self.scan_callback.on_scan_event(ScanEvent::Discovered(discovered));
            }
        } else {
            error!("Failed to receive data event");
        }
        ProcessOutput::Continue
    }
}

/// Wraps a [`ScanHandle`] together with the receiver of BleResult.
/// This wrapping helps to poll the optional receiver only after it is available.
struct DataEventReceiver {
    scanner: Option<Box<dyn ScanHandle>>,
    receiver: Option<UnboundedReceiver<BleResult>>,
}

impl DataEventReceiver {
    fn new() -> Self {
        Self { scanner: None, receiver: None }
    }
    async fn next(&mut self) -> Option<BleResult> {
        if let Some(receiver) = self.receiver.as_mut() {
            receiver.recv().await
        } else {
            error!("Try to receive data event before the receiver is ready.");
            None
        }
    }
    fn is_available(&self) -> bool {
        self.receiver.is_some()
    }

    fn reset(&mut self, scanner: Box<dyn ScanHandle>, receiver: UnboundedReceiver<BleResult>) {
        self.scanner = Some(scanner);
        self.receiver = Some(receiver);
    }

    async fn stop(&mut self) -> Result<(), ScanError> {
        if let Some(mut receiver) = self.receiver.take() {
            receiver.close();
        } else {
            return Err(ScanError::FailedToStop);
        }
        if let Some(scanner) = self.scanner.take() {
            scanner.stop_scanning().await
        } else {
            Err(ScanError::FailedToStop)
        }
    }
}

impl From<&BleResult> for ScanId {
    fn from(value: &BleResult) -> Self {
        let mut s = DefaultHasher::new();
        value.identifier.hash(&mut s);
        if let Some(presence_adv) = value.data.get(&PRESENCE_UUID) {
            presence_adv.hash(&mut s);
        }
        Self { id: s.finish() }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[cfg(target_vendor = "apple")]
mod tests {
    use crate::scan_provider::ble_scan_processor::PRESENCE_UUID;
    use crate::scan_provider::ScanId;
    use ble::api::identifier::Identifier;
    use ble::api::BleResult;
    use std::collections::HashMap;
    use std::hash::{DefaultHasher, Hash, Hasher};

    #[test]
    fn from_ble_result_to_scan_id() {
        let mut ble_result = BleResult::get_default();
        ble_result.identifier = Identifier::new(PRESENCE_UUID.to_uuid().unwrap());
        ble_result.data = HashMap::from([(PRESENCE_UUID, vec![1, 2, 3])]);
        let scan_id: ScanId = (&ble_result).into();

        let mut expected_hasher = DefaultHasher::new();
        ble_result.identifier.hash(&mut expected_hasher);
        ble_result.data.get(&PRESENCE_UUID).unwrap().hash(&mut expected_hasher);
        assert_eq!(scan_id, ScanId { id: expected_hasher.finish() });
    }
}
