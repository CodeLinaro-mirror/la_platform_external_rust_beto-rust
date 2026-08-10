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
use crate::platform::macos::l2cap_channel::L2CAPChannel;
use crate::platform::macos::peripheral_manager::{
    PeripheralManager, PeripheralManagerDelegateEvent,
};
use async_trait::async_trait;
use log::{debug, info, warn};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::sync::watch::{Receiver, Sender};

mod advertise;
mod ascii85;
mod central_manager;
mod central_manager_delegate;
mod l2cap_channel;
mod l2cap_reader;
mod l2cap_writer;
mod peripheral_delegate;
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
    /// Persistent shared central manager for scanning.
    central_manager: Arc<CentralManager>,
    /// Persistent shared peripheral manager for advertising.
    peripheral_manager: Arc<PeripheralManager>,
}

pub(crate) struct Scanner {
    request_timeout: Duration,
    /// Manages the BLE scanning.
    central_manager: Arc<CentralManager>,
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
    peripheral_manager: Arc<PeripheralManager>,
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

pub struct L2capConnectionImpl {
    #[allow(dead_code)]
    central_manager: Option<CentralManager>,
    channel: Option<L2CAPChannel>,
}

impl L2capConnectionImpl {
    pub(crate) fn new_with_manager(
        central_manager: Option<CentralManager>,
        channel: Option<L2CAPChannel>,
    ) -> Self {
        Self { central_manager, channel }
    }

    pub(crate) fn new_with_channel(channel: L2CAPChannel) -> Self {
        Self { central_manager: None, channel: Some(channel) }
    }
}

impl L2capConnection for L2capConnectionImpl {
    fn close(self: Box<Self>) {
        if let Some(channel) = self.channel.as_ref() {
            channel.close();
        }
    }

    fn reader(
        &mut self,
    ) -> Result<Box<dyn std::io::Read + Send + Sync + 'static>, L2capConnectionError> {
        if let Some(channel) = self.channel.as_ref() {
            channel.reader().ok_or(L2capConnectionError::FailedToConnect)
        } else {
            Err(L2capConnectionError::FailedToConnect)
        }
    }

    fn writer(
        &mut self,
    ) -> Result<Box<dyn std::io::Write + Send + Sync + 'static>, L2capConnectionError> {
        if let Some(channel) = self.channel.as_ref() {
            channel.writer().ok_or(L2capConnectionError::FailedToConnect)
        } else {
            Err(L2capConnectionError::FailedToConnect)
        }
    }
}

pub struct L2capServerImpl {
    peripheral_manager: PeripheralManager,
    psm: AtomicU16,
    event_tx: RwLock<Option<UnboundedSender<Box<dyn L2capConnection>>>>,
    event_rx: RwLock<Option<UnboundedReceiver<Box<dyn L2capConnection>>>>,
}

impl L2capServerImpl {
    pub(crate) fn new() -> Result<Self, L2capConnectionError> {
        let (sender, receiver) = mpsc::unbounded_channel();

        Ok(Self {
            peripheral_manager: PeripheralManager::new()
                .map_err(|_| L2capConnectionError::ServerStartFailure)?,
            psm: 0.into(),
            event_tx: RwLock::new(Some(sender)),
            event_rx: RwLock::new(Some(receiver)),
        })
    }

    pub(crate) fn listen(&self) -> bool {
        let psm = self.peripheral_manager.start_l2cap_server();
        self.psm.store(psm, Ordering::Relaxed);
        true
    }
}

impl L2capServer for L2capServerImpl {
    #[allow(clippy::expect_used)]
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        let mut rx = self.peripheral_manager.subscribe();
        let sender = self.event_tx.read().expect("event_tx lock poisoned").as_ref().cloned();

        _ = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if let PeripheralManagerDelegateEvent::L2CAPChannelOpened(
                            _manager,
                            channel,
                            error,
                        ) = event
                        {
                            if error.is_none() {
                                info!("L2CAP: Successfully accepted incoming CoC connection");

                                let connection = L2capConnectionImpl::new_with_channel(channel);
                                if let Some(sender_ref) = sender.as_ref() {
                                    _ = sender_ref.send(Box::new(connection));
                                }
                                debug!(
                                    "L2CAP: Dispatched incoming CoC handle to discovery manager"
                                );
                            } else {
                                warn!("L2CAP: Failed to accept incoming CoC connection: {error:?}");
                            }
                        }
                    }
                    Err(e) => {
                        info!(
                            "L2CAP: Exiting incoming CoC connection listener thread due to: {e:?}"
                        );
                        break;
                    }
                }
            }
        });

        let event_rx_option = self.event_rx.get_mut().expect("event_rx lock poisoned");
        event_rx_option.take().ok_or(L2capConnectionError::FailedToConnect)
    }

    fn psm(&self) -> u16 {
        self.psm.load(Ordering::Relaxed)
    }

    fn stop(self: Box<Self>) {}
}

#[async_trait]
impl BleApi for Ble {
    fn get(request_timeout: Duration) -> Result<Self, BleLibError> {
        let (ble_state_sender, _) = watch::channel(BleState::default());
        let central_manager = Arc::new(CentralManager::new()?);
        let peripheral_manager = Arc::new(PeripheralManager::new()?);
        let mac_ble =
            Ble { request_timeout, ble_state_sender, central_manager, peripheral_manager };
        Ok(mac_ble)
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        info!("Starting scan in iOS.");
        let mut scanner = Scanner::new(
            self.request_timeout,
            self.central_manager.clone(),
            self.ble_state_sender.clone(),
            request.scan_filter,
        )?;
        scanner.start_scan().await?;
        Ok(Box::new(scanner))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let mut advertiser = Advertiser::new(
            self.request_timeout,
            self.peripheral_manager.clone(),
            self.ble_state_sender.clone(),
        )?;
        advertiser.start_advertise(request).await?;
        Ok(Box::new(advertiser))
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        // TODO: use class based logging prefix.
        info!("MACOS: start_l2cap_listening is called.");
        let l2cap_server = L2capServerImpl::new()?;
        _ = l2cap_server.listen();

        Ok(Box::new(l2cap_server))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        info!("connect_to_ble_l2cap_server is called on identifier {identifier:?} and psm {psm}");

        let central_manager =
            CentralManager::new().map_err(|_| L2capConnectionError::FailedToConnect)?;

        let channel = central_manager.connect(identifier, psm);
        if channel.is_none() {
            return Err(L2capConnectionError::FailedToConnect);
        }
        let connection = L2capConnectionImpl::new_with_manager(Some(central_manager), channel);

        Ok(Box::new(connection))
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
        Err(GattError::OperationNotPermitted)
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        Err(GattError::OperationNotPermitted)
    }
}
