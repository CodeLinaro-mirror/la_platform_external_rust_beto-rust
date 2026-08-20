// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::{
    make_identifier, AdvState, GattConnector, L2capConnector, ScanState, VirtualBleAdvertisement,
    VirtualBleDevice,
};
use crate::api::identifier::Identifier;
use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, AdvertisingState, BleApi, BleLibError,
    BleResult, BleState, Capabilities, GattClient, GattClientEvent, GattConnectionState, GattError,
    GattServer, GattServerConnectionState, GattServerEvent, GattService, L2capConnection,
    L2capConnectionError, L2capServer, ScanError, ScanHandle, ScanRequest, ScanningState,
};
use async_trait::async_trait;
use crossbeam::channel::{Receiver, Sender};
use log::info;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{
    mpsc::{self, unbounded_channel, UnboundedReceiver},
    oneshot, watch,
};

// -----------------------------------------------------------------------------
// InMemory L2CAP Connection
// -----------------------------------------------------------------------------

pub(crate) struct InMemoryL2capConnection {
    pub(crate) sender: Sender<Vec<u8>>,
    pub(crate) receiver: Receiver<Vec<u8>>,
    pub(crate) reader_taken: bool,
    pub(crate) writer_taken: bool,
}

pub(crate) struct InMemoryL2capReader {
    receiver: Receiver<Vec<u8>>,
    current_chunk: std::io::Cursor<Vec<u8>>,
}

impl Read for InMemoryL2capReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            // First try reading from the current chunk
            let read_bytes = self.current_chunk.read(buf)?;
            if read_bytes > 0 {
                return Ok(read_bytes);
            }
            // If current chunk is empty, read next chunk from channel (blocking!)
            match self.receiver.recv() {
                Ok(chunk) => {
                    self.current_chunk = std::io::Cursor::new(chunk);
                }
                Err(_) => {
                    // Channel disconnected means EOF
                    return Ok(0);
                }
            }
        }
    }
}

pub(crate) struct InMemoryL2capWriter {
    sender: Sender<Vec<u8>>,
}

impl Write for InMemoryL2capWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sender.send(buf.to_vec()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Connection closed")
        })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl L2capConnection for InMemoryL2capConnection {
    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        if self.reader_taken {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        self.reader_taken = true;
        Ok(Box::new(InMemoryL2capReader {
            receiver: self.receiver.clone(),
            current_chunk: std::io::Cursor::new(Vec::new()),
        }))
    }

    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        if self.writer_taken {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        self.writer_taken = true;
        Ok(Box::new(InMemoryL2capWriter { sender: self.sender.clone() }))
    }

    fn close(self: Box<Self>) {
        // Closing is handled implicitly by dropping the crossbeam channels
    }
}

// -----------------------------------------------------------------------------
// Virtual BLE API Shared State
// -----------------------------------------------------------------------------

struct SharedState {
    active_slots: HashMap<Identifier, u8>,
    active_advertisements: HashMap<Identifier, VirtualBleAdvertisement>,
    l2cap_servers: HashMap<u16, mpsc::UnboundedSender<Box<dyn L2capConnection>>>,
    connected_clients:
        HashMap<Identifier, mpsc::UnboundedSender<Result<GattClientEvent, GattError>>>,
    gatt_server_tx: Option<mpsc::UnboundedSender<Result<GattServerEvent, GattError>>>,
    gatt_server_pending_responses:
        Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
    gatt_services: Vec<GattService>,
    adv_state_tx: watch::Sender<AdvState>,
    scan_state_tx: watch::Sender<ScanState>,
    l2cap_connector: Option<L2capConnector>,
    gatt_connector: Option<GattConnector>,
}

// -----------------------------------------------------------------------------
// Virtual BLE API
// -----------------------------------------------------------------------------

/// Virtual implementation of `BleApi` that interacts with a `BleEnvironment`.
#[derive(Clone)]
pub struct VirtualBleApi {
    id: Identifier,
    device_id: u64,
    max_adv_slot: u8,
    support_extended_adv: bool,
    support_l2cap: bool,
    state: watch::Receiver<BleState>,
    state_tx: watch::Sender<BleState>,
    shared_state: Arc<Mutex<SharedState>>,

    adv_state_rx: watch::Receiver<AdvState>,
    scan_state_rx: watch::Receiver<ScanState>,
}

impl VirtualBleApi {
    /// Creates a new `VirtualBleApi` instance associated with a device ID.
    pub fn new(
        device_id: u64,
        max_adv_slot: u8,
        support_extended_adv: bool,
        support_l2cap: bool,
    ) -> Self {
        let (tx, rx) =
            watch::channel(BleState { advertise: AdvertisingState::On, scan: ScanningState::On });
        let primary_id = make_identifier(device_id, 0);

        let (adv_state_tx, adv_state_rx) = watch::channel(AdvState::default());
        let (scan_state_tx, scan_state_rx) = watch::channel(ScanState::default());

        Self {
            id: primary_id,
            device_id,
            max_adv_slot,
            support_extended_adv,
            support_l2cap,
            state: rx,
            state_tx: tx,
            shared_state: Arc::new(Mutex::new(SharedState {
                active_slots: HashMap::new(),
                active_advertisements: HashMap::new(),
                l2cap_servers: HashMap::new(),
                connected_clients: HashMap::new(),
                gatt_server_tx: None,
                gatt_server_pending_responses: Arc::new(Mutex::new(HashMap::new())),
                gatt_services: Vec::new(),
                adv_state_tx,
                scan_state_tx,
                l2cap_connector: None,
                gatt_connector: None,
            })),
            adv_state_rx,
            scan_state_rx,
        }
    }

    /// Returns the unique identifier of this virtual BLE device.
    pub fn id(&self) -> &Identifier {
        &self.id
    }

    /// Returns the raw device ID.
    pub fn device_id(&self) -> u64 {
        self.device_id
    }

    /// Sets the BLE radio state (On/Off) for simulation.
    pub fn set_radio_enabled(&self, enabled: bool) {
        let state = if enabled {
            BleState { advertise: AdvertisingState::On, scan: ScanningState::On }
        } else {
            BleState { advertise: AdvertisingState::Off, scan: ScanningState::Off }
        };
        let _ = self.state_tx.send(state);
    }

    /// Returns the number of connected GATT clients.
    pub fn get_connected_clients_count(&self) -> usize {
        self.shared_state.lock().unwrap_or_else(|e| e.into_inner()).connected_clients.len()
    }
}

impl VirtualBleDevice for VirtualBleApi {
    fn id(&self) -> u64 {
        self.device_id
    }

    fn adv_state_rx(&self) -> watch::Receiver<AdvState> {
        self.adv_state_rx.clone()
    }

    fn scan_state_rx(&self) -> watch::Receiver<ScanState> {
        self.scan_state_rx.clone()
    }

    fn set_l2cap_connector(&self, connector: L2capConnector) {
        self.shared_state.lock().unwrap_or_else(|e| e.into_inner()).l2cap_connector =
            Some(connector);
    }

    fn open_l2cap_servers(&self) -> HashMap<u16, mpsc::UnboundedSender<Box<dyn L2capConnection>>> {
        self.shared_state.lock().unwrap_or_else(|e| e.into_inner()).l2cap_servers.clone()
    }

    fn set_gatt_connector(&self, connector: GattConnector) {
        self.shared_state.lock().unwrap_or_else(|e| e.into_inner()).gatt_connector =
            Some(connector);
    }

    fn open_gatt_server(
        &self,
    ) -> Option<(
        mpsc::UnboundedSender<Result<GattServerEvent, GattError>>,
        Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
        Vec<GattService>,
    )> {
        let shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
        let tx = shared.gatt_server_tx.clone()?;
        Some((tx, shared.gatt_server_pending_responses.clone(), shared.gatt_services.clone()))
    }

    fn register_gatt_client(
        &self,
        client_id: Identifier,
        tx: mpsc::UnboundedSender<Result<GattClientEvent, GattError>>,
    ) {
        let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = shared.connected_clients.insert(client_id, tx);
        if let Some(ref server_tx) = shared.gatt_server_tx {
            let _ = server_tx.send(Ok(GattServerEvent::ClientConnectionStateChanged {
                state: GattServerConnectionState {
                    client: client_id,
                    state: GattConnectionState::Connected,
                },
            }));
        }
    }
}

#[async_trait]
impl BleApi for VirtualBleApi {
    fn get(_timeout: Duration) -> Result<Self, BleLibError> {
        Err(BleLibError::Internal("Use new()".to_string()))
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        let (tx, events_rx) = unbounded_channel();

        if self.state.borrow().scan == ScanningState::Off {
            return Ok(Box::new(VirtualScanHandle {
                receiver: Some(events_rx),
                shared_state: self.shared_state.clone(),
            }));
        }
        let filter_uuid = request.scan_filter.uuid.uuid;
        println!(
            "[VirtualBleApi] start_scan called for {:?} filtering for {:?}",
            self.id, filter_uuid
        );

        // Update ScanState watch
        {
            let shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
            let _ = shared.scan_state_tx.send(ScanState::Scanning {
                filter: request.scan_filter,
                priority: request.scan_priority,
                sender: tx,
            });
        }

        // Wrap the receiver to filter out our own advertisements
        let (filtered_tx, filtered_rx) = unbounded_channel();
        let shared_state_clone = self.shared_state.clone();
        let scanner_primary_id = self.id;

        let _handle = tokio::spawn(async move {
            let mut events_rx = events_rx;
            while let Some(res) = events_rx.recv().await {
                let is_own = {
                    let shared = shared_state_clone.lock().unwrap_or_else(|e| e.into_inner());
                    shared.active_slots.contains_key(&res.identifier)
                };
                if is_own || res.identifier == scanner_primary_id {
                    continue;
                }
                if filtered_tx.send(res).is_err() {
                    break;
                }
            }
        });

        Ok(Box::new(VirtualScanHandle {
            receiver: Some(filtered_rx),
            shared_state: self.shared_state.clone(),
        }))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        if self.state.borrow().advertise == AdvertisingState::Off {
            return Ok(Box::new(VirtualAdvertiseHandle {
                id: self.id,
                shared_state: self.shared_state.clone(),
                is_active: false,
            }));
        }
        let mut uuid_data = HashMap::new();
        for (uuid, data) in &request.data {
            println!(
                "[VirtualBleApi] start_advertise: id={:?}, uuid={:?}, data_len={:?}",
                self.id,
                uuid,
                data.len()
            );
            let _ = uuid_data.insert(*uuid, data.clone());
        }

        // Simulating legacy/extended based on data size.
        let is_legacy = uuid_data.values().map(|v| v.len()).sum::<usize>() <= 24;
        if (request.is_extended_adv || !is_legacy) && !self.support_extended_adv {
            return Err(AdvertiseError::FeatureUnsupported);
        }

        let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
        if shared.active_slots.len() >= self.max_adv_slot as usize {
            return Err(AdvertiseError::TooManyAdvertisers);
        }

        // Find the first free slot index
        let mut slot_index = None;
        for i in 0..self.max_adv_slot {
            if !shared.active_slots.values().any(|&v| v == i) {
                slot_index = Some(i);
                break;
            }
        }
        let slot_index = slot_index.ok_or(AdvertiseError::TooManyAdvertisers)?;

        // Generate arbitrary identifier using uuid
        let arbitrary_identifier = {
            #[cfg(all(target_vendor = "apple", not(feature = "jni")))]
            {
                Identifier::new(uuid::Uuid::new_v4())
            }
            #[cfg(not(all(target_vendor = "apple", not(feature = "jni"))))]
            {
                let uuid = uuid::Uuid::new_v4();
                let mut addr = [0u8; 6];
                addr.copy_from_slice(&uuid.as_bytes()[0..6]);
                Identifier::new(crate::api::identifier::BleAddress::new(
                    addr,
                    crate::api::identifier::BleAddressType::Random,
                ))
            }
        };

        let _ = shared.active_slots.insert(arbitrary_identifier, slot_index);
        let advertisement = VirtualBleAdvertisement {
            advertiser_id: arbitrary_identifier,
            data: uuid_data,
            is_legacy,
        };
        let _ = shared.active_advertisements.insert(arbitrary_identifier, advertisement);

        let _ = shared
            .adv_state_tx
            .send(AdvState { advertisements: shared.active_advertisements.clone() });

        Ok(Box::new(VirtualAdvertiseHandle {
            id: arbitrary_identifier,
            shared_state: self.shared_state.clone(),
            is_active: true,
        }))
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        if !self.support_l2cap {
            return Err(L2capConnectionError::ServerStartFailure);
        }
        let psm = 1234;
        println!("[VirtualBleApi] start_l2cap_listening called on psm {psm} for {:?}", self.id);

        let (tx, rx) = mpsc::unbounded_channel();
        {
            let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
            if shared.l2cap_servers.insert(psm, tx).is_some() {
                return Err(L2capConnectionError::ServerStartFailure);
            }
        }

        Ok(Box::new(VirtualL2capServer {
            psm,
            receiver: Some(rx),
            shared_state: self.shared_state.clone(),
        }))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        if !self.support_l2cap {
            return Err(L2capConnectionError::FailedToConnect);
        }

        let connector = self
            .shared_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .l2cap_connector
            .clone()
            .ok_or(L2capConnectionError::FailedToConnect)?;

        info!("[VirtualBleApi] Connecting to L2CAP server {identifier:?} on psm {psm}");
        connector(identifier, psm)
    }

    fn get_capabilities(&self) -> Capabilities {
        Capabilities { extended_adv_supported: self.support_extended_adv }
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(self.state.borrow().clone())
    }

    fn settings_watch(&self) -> Result<watch::Receiver<BleState>, BleLibError> {
        Ok(self.state.clone())
    }

    fn connect_gatt(&self, identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        let connector = self
            .shared_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .gatt_connector
            .clone()
            .ok_or(GattError::DeviceNotFound)?;

        let (client_tx, client_rx) = unbounded_channel();
        let (server_tx, pending_responses, services) = connector(identifier, client_tx)?;

        Ok(Box::new(VirtualGattClient {
            services,
            server_tx,
            client_rx: Arc::new(Mutex::new(Some(client_rx))),
            pending_responses,
            client_id: self.id,
            next_request_id: Arc::new(Mutex::new(0)),
            connected: std::sync::atomic::AtomicBool::new(true),
        }))
    }

    fn start_gatt_server(&self, service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        let (tx, rx) = unbounded_channel();
        {
            let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
            shared.gatt_server_tx = Some(tx);
            shared.gatt_services = vec![service.clone()];
        }

        Ok(Box::new(VirtualGattServer {
            server_rx: Arc::new(Mutex::new(Some(rx))),
            shared_state: self.shared_state.clone(),
            services: vec![service],
        }))
    }
}

// -----------------------------------------------------------------------------
// Virtual Handles
// -----------------------------------------------------------------------------

/// Virtual scan handle.
pub struct VirtualScanHandle {
    receiver: Option<UnboundedReceiver<BleResult>>,
    shared_state: Arc<Mutex<SharedState>>,
}

impl Drop for VirtualScanHandle {
    fn drop(&mut self) {
        if let Ok(shared) = self.shared_state.lock() {
            let _ = shared.scan_state_tx.send(ScanState::Stopped);
        }
    }
}

#[async_trait]
impl ScanHandle for VirtualScanHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.receiver.take().ok_or(ScanError::FailedToStart)
    }
    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        Ok(())
    }
}

/// Virtual advertise handle.
pub struct VirtualAdvertiseHandle {
    id: Identifier,
    shared_state: Arc<Mutex<SharedState>>,
    is_active: bool,
}

impl Drop for VirtualAdvertiseHandle {
    fn drop(&mut self) {
        if self.is_active {
            if let Ok(mut shared) = self.shared_state.lock() {
                let _ = shared.active_slots.remove(&self.id);
                let _ = shared.active_advertisements.remove(&self.id);
                let _ = shared
                    .adv_state_tx
                    .send(AdvState { advertisements: shared.active_advertisements.clone() });
            }
        }
    }
}

#[async_trait]
impl AdvertiseHandle for VirtualAdvertiseHandle {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        Ok(())
    }
}

/// Virtual L2CAP server.
pub struct VirtualL2capServer {
    psm: u16,
    receiver: Option<mpsc::UnboundedReceiver<Box<dyn L2capConnection>>>,
    shared_state: Arc<Mutex<SharedState>>,
}

impl Drop for VirtualL2capServer {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared_state.lock() {
            let _ = shared.l2cap_servers.remove(&self.psm);
        }
    }
}

#[async_trait]
impl L2capServer for VirtualL2capServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        self.receiver.take().ok_or(L2capConnectionError::AlreadySubscribed)
    }
    fn psm(&self) -> u16 {
        self.psm
    }
    fn stop(self: Box<Self>) {}
}

// -----------------------------------------------------------------------------
// GATT Implementations
// -----------------------------------------------------------------------------

/// Virtual GATT client.
pub struct VirtualGattClient {
    services: Vec<GattService>,
    server_tx: mpsc::UnboundedSender<Result<GattServerEvent, GattError>>,
    client_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<Result<GattClientEvent, GattError>>>>>,
    pending_responses: Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
    client_id: Identifier,
    next_request_id: Arc<Mutex<i32>>,
    connected: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl GattClient for VirtualGattClient {
    async fn read_characteristic(
        &self,
        characteristic: &crate::api::GattCharacteristic,
    ) -> Result<Vec<u8>, GattError> {
        let request_id = {
            let mut id = self.next_request_id.lock().unwrap_or_else(|e| e.into_inner());
            *id += 1;
            *id
        };
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending_responses.lock().unwrap_or_else(|e| e.into_inner());
            let _ = pending.insert(request_id, tx);
        }
        let _ = self.server_tx.send(Ok(GattServerEvent::CharacteristicReadRequest {
            client: self.client_id,
            request_id,
            handle: characteristic.handle.unwrap_or(0),
            uuid: characteristic.uuid,
            offset: 0,
        }));
        rx.await.map_err(|_| GattError::PlatformError)?
    }

    async fn write_characteristic(
        &self,
        characteristic: &crate::api::GattCharacteristic,
        data: &[u8],
        write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        let request_id = {
            let mut id = self.next_request_id.lock().unwrap_or_else(|e| e.into_inner());
            *id += 1;
            *id
        };
        match write_type {
            crate::api::GattWriteType::WithResponse => {
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending =
                        self.pending_responses.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = pending.insert(request_id, tx);
                }
                let _ = self.server_tx.send(Ok(GattServerEvent::CharacteristicWriteRequest {
                    client: self.client_id,
                    request_id,
                    handle: characteristic.handle.unwrap_or(0),
                    uuid: characteristic.uuid,
                    offset: 0,
                    data: data.to_vec(),
                }));
                let _ = rx.await.map_err(|_| GattError::PlatformError)?;
            }
            crate::api::GattWriteType::WithoutResponse => {
                let _ = self.server_tx.send(Ok(GattServerEvent::CharacteristicWriteRequest {
                    client: self.client_id,
                    request_id,
                    handle: characteristic.handle.unwrap_or(0),
                    uuid: characteristic.uuid,
                    offset: 0,
                    data: data.to_vec(),
                }));
            }
        }
        Ok(())
    }

    async fn set_characteristic_notification(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
        _enable: bool,
    ) -> Result<(), GattError> {
        Ok(())
    }

    async fn read_descriptor(
        &self,
        descriptor: &crate::api::GattDescriptor,
    ) -> Result<Vec<u8>, GattError> {
        let request_id = {
            let mut id = self.next_request_id.lock().unwrap_or_else(|e| e.into_inner());
            *id += 1;
            *id
        };
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending_responses.lock().unwrap_or_else(|e| e.into_inner());
            let _ = pending.insert(request_id, tx);
        }
        let _ = self.server_tx.send(Ok(GattServerEvent::DescriptorReadRequest {
            client: self.client_id,
            request_id,
            handle: descriptor.handle.unwrap_or(0),
            uuid: descriptor.uuid,
            offset: 0,
        }));
        rx.await.map_err(|_| GattError::PlatformError)?
    }

    async fn write_descriptor(
        &self,
        descriptor: &crate::api::GattDescriptor,
        data: &[u8],
    ) -> Result<(), GattError> {
        let request_id = {
            let mut id = self.next_request_id.lock().unwrap_or_else(|e| e.into_inner());
            *id += 1;
            *id
        };
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending_responses.lock().unwrap_or_else(|e| e.into_inner());
            let _ = pending.insert(request_id, tx);
        }
        let _ = self.server_tx.send(Ok(GattServerEvent::DescriptorWriteRequest {
            client: self.client_id,
            request_id,
            handle: descriptor.handle.unwrap_or(0),
            uuid: descriptor.uuid,
            offset: 0,
            data: data.to_vec(),
        }));
        let _ = rx.await.map_err(|_| GattError::PlatformError)?;
        Ok(())
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        Ok(self.services.clone())
    }

    async fn disconnect(&self) -> Result<(), GattError> {
        if self.connected.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let _ = self.server_tx.send(Ok(GattServerEvent::ClientConnectionStateChanged {
                state: crate::api::GattServerConnectionState {
                    client: self.client_id,
                    state: crate::api::GattConnectionState::Disconnected,
                },
            }));
        }
        Ok(())
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattClientEvent, GattError>>, GattError> {
        self.client_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or(GattError::PlatformError)
    }
}

impl Drop for VirtualGattClient {
    fn drop(&mut self) {
        if self.connected.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let _ = self.server_tx.send(Ok(GattServerEvent::ClientConnectionStateChanged {
                state: crate::api::GattServerConnectionState {
                    client: self.client_id,
                    state: crate::api::GattConnectionState::Disconnected,
                },
            }));
        }
    }
}

/// Virtual GATT server.
pub struct VirtualGattServer {
    server_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<Result<GattServerEvent, GattError>>>>>,
    shared_state: Arc<Mutex<SharedState>>,
    services: Vec<GattService>,
}

impl Drop for VirtualGattServer {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared_state.lock() {
            shared.gatt_server_tx = None;
            shared.gatt_services = Vec::new();
        }
    }
}

#[async_trait]
impl GattServer for VirtualGattServer {
    async fn notify_characteristic(
        &self,
        client: Identifier,
        characteristic: &crate::api::GattCharacteristic,
        data: &[u8],
        _write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client_tx) = shared.connected_clients.get(&client) {
            let send_result = client_tx.send(Ok(GattClientEvent::Notification {
                handle: characteristic.handle.unwrap_or(0),
                uuid: characteristic.uuid,
                data: data.to_vec(),
            }));
            if send_result.is_err() {
                let _ = shared.connected_clients.remove(&client);
            }
        }
        Ok(())
    }

    async fn stop(self: Box<Self>) -> Result<(), GattError> {
        Ok(())
    }

    async fn send_response(
        &self,
        _client: Identifier,
        request_id: i32,
        status: crate::api::GattStatus,
        _offset: i32,
        value: Option<&[u8]>,
    ) -> Result<(), GattError> {
        let shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending =
            shared.gatt_server_pending_responses.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = pending.remove(&request_id) {
            match status {
                crate::api::GattStatus::Success => {
                    let _ = tx.send(Ok(value.unwrap_or_default().to_vec()));
                }
                crate::api::GattStatus::Failure => {
                    let _ = tx.send(Err(GattError::PlatformError));
                }
            }
        }
        Ok(())
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattServerEvent, GattError>>, GattError> {
        self.server_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or(GattError::PlatformError)
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        Ok(self.services.clone())
    }
}
