// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use crate::api::identifier::Identifier;
use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, AdvertisingState, BleApi, BleLibError,
    BleState, Capabilities, GattClient, GattError, GattServer, GattService, L2capConnection,
    L2capConnectionError, L2capServer, ScanError, ScanHandle, ScanRequest, ScanningState,
};
use async_trait::async_trait;
use std::time::Duration;
use tokio::sync::watch;
use windows::Devices::Bluetooth::BluetoothAdapter;

mod advertise;
mod error;
mod scan;
mod utils;

type WindowsError = windows::core::Error;

/// Ble is a light-weight handle to access Windows BLE APIs.
#[derive(Clone)]
pub struct Ble {
    state_sender: watch::Sender<BleState>,
    advertiser: advertise::Advertiser,
    capabilities: Capabilities,
    scanner: scan::Scanner,
}

#[async_trait]
impl BleApi for Ble {
    fn get(_request_timeout: Duration) -> Result<Self, BleLibError> {
        let adapter = BluetoothAdapter::GetDefaultAsync()?.join()?;
        let capabilities =
            Capabilities { extended_adv_supported: adapter.IsExtendedAdvertisingSupported()? };
        let advertiser = advertise::Advertiser::new(capabilities)
            .map_err(|e| BleLibError::System(e.to_string()))?;
        let scanner = scan::Scanner::create().map_err(|e| BleLibError::System(e.to_string()))?;
        let (state_sender, _) = watch::channel(BleState::default());
        Ok(Ble { state_sender, advertiser, capabilities, scanner })
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        let scanner = self.scanner.start_scan(request)?;
        let _ = self.state_sender.send_if_modified(|cur_state| {
            let old_state = std::mem::replace(&mut cur_state.scan, ScanningState::On);
            old_state == ScanningState::On
        });
        Ok(scanner)
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let advertiser = self.advertiser.start(request).await?;
        let _ = self.state_sender.send_if_modified(|cur_state| {
            let old_state = std::mem::replace(&mut cur_state.advertise, AdvertisingState::On);
            old_state == AdvertisingState::On
        });
        Ok(advertiser)
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        // Windows doesn't support L2CAP yet.
        unimplemented!()
    }

    fn connect_to_ble_l2cap_server(
        &self,
        _identifier: Identifier,
        _psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        // Windows doesn't support L2CAP yet.
        unimplemented!()
    }

    fn get_capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(self.state_sender.borrow().clone())
    }

    fn settings_watch(&self) -> Result<watch::Receiver<BleState>, BleLibError> {
        Ok(self.state_sender.subscribe())
    }

    fn connect_gatt(&self, _identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        todo!()
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        todo!()
    }
}
