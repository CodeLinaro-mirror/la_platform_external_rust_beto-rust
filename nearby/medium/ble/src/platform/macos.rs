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
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, BleApi, BleLibError, BleResult, BleState,
    Capabilities, GattClient, GattError, GattServer, GattService, L2capConnection,
    L2capConnectionError, L2capServer, ScanError, ScanFilter, ScanHandle, ScanRequest,
};
use crate::platform::macos::central_manager::CentralManager;
use crate::platform::macos::peripheral_manager::PeripheralManager;
use async_trait::async_trait;
use log::info;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::sync::watch::{Receiver, Sender};

mod advertise;
mod ascii85;
mod central_manager;
mod central_manager_delegate;
mod peripheral_manager;
mod scan;
mod utils;

/// Ble is a light-weight handle to access iOS BLE APIs.
#[derive(Clone)]
pub struct Ble {
    /// The timeout duration for BLE requests.
    request_timeout: Duration,
    /// A sender for broadcasting changes in the overall BLE state.
    ble_state_sender: Sender<BleState>,
}

pub(crate) struct Scanner {
    request_timeout: Duration,
    /// Manages the BLE scanning.
    central_manager: CentralManager,
    /// A sender for broadcasting changes in the overall BLE state.
    ble_state_sender: Sender<BleState>,
    /// A filter for scan results before reporting `BleResult`s back allowing clients
    /// to specify criteria for discovered peripherals.
    scan_filter: ScanFilter,
    /// A sender for broadcasting scanning results.
    scan_event_sender: UnboundedSender<BleResult>,
    /// A receiver for receiving scanning results.
    /// Optional, since it will be passed into the caller.
    scan_event_receiver: Option<UnboundedReceiver<BleResult>>,
}

pub(crate) struct Advertiser {
    request_timeout: Duration,
    peripheral_manager: PeripheralManager,
    /// A sender for broadcasting changes in the overall BLE state.
    ble_state_sender: Sender<BleState>,
    /// A sender for broadcasting advertising events.
    advertise_event_sender: Sender<AdvertisingEvent>,
}

#[derive(Debug, PartialEq, Default)]
pub(crate) enum AdvertisingEvent {
    #[default]
    Stopped,
    Started,
    StartFailed(String),
}

#[async_trait]
impl BleApi for Ble {
    fn get(request_timeout: Duration) -> Result<Self, BleLibError> {
        let (ble_state_sender, _) = watch::channel(BleState::default());
        let mac_ble = Ble { request_timeout, ble_state_sender };
        Ok(mac_ble)
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        info!("Starting scan in iOS.");
        let mut scanner =
            Scanner::new(self.request_timeout, self.ble_state_sender.clone(), request.scan_filter)?;
        scanner.start_scan().await?;
        Ok(Box::new(scanner))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let mut advertiser = Advertiser::new(self.request_timeout, self.ble_state_sender.clone())?;
        advertiser.start_advertise(request).await?;
        Ok(Box::new(advertiser))
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        todo!()
    }

    fn connect_to_ble_l2cap_server(
        &self,
        _identifier: Identifier,
        _psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        todo!()
    }

    fn get_capabilities(&self) -> Capabilities {
        let extended_adv_supported = CentralManager::supports_extended_scan();
        Capabilities { extended_adv_supported }
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(CentralManager::new()?.get_state().into())
    }

    fn settings_watch(&self) -> Result<Receiver<BleState>, BleLibError> {
        Ok(self.ble_state_sender.subscribe())
    }

    fn connect_gatt(&self, _identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        todo!()
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        todo!()
    }
}
