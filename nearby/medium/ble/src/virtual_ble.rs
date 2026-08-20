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

#![allow(clippy::type_complexity)]

/// Device implementation of Virtual BLE.
pub mod device;
/// Environment/Hub implementation of Virtual BLE.
pub mod environment;

pub use device::VirtualBleApi;
pub use environment::VirtualBleHub;

use crate::api::identifier::Identifier;
use crate::api::uuids::BleUuid;
use crate::api::{
    BleApi, BleResult, GattClientEvent, GattError, GattServerEvent, GattService, L2capConnection,
    L2capConnectionError, ScanFilter, ScanPriority,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot, watch};

/// Represents a simulated BLE advertisement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualBleAdvertisement {
    /// The unique identifier of the advertiser.
    pub advertiser_id: Identifier,
    /// The GATT service data being broadcast.
    pub data: HashMap<BleUuid, Vec<u8>>,
    /// Whether this is a Legacy BLE advertisement (limited size).
    pub is_legacy: bool,
}

/// The advertising state of a Virtual BLE device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvState {
    /// Currently active advertisements on this device, mapped by slot ID.
    pub advertisements: HashMap<Identifier, VirtualBleAdvertisement>,
}

/// The scanning state of a Virtual BLE device.
#[derive(Clone, Debug)]
pub enum ScanState {
    /// Scanning is stopped.
    Stopped,
    /// Scanning is active with the specified parameters.
    Scanning {
        /// The scan filter.
        filter: ScanFilter,
        /// The scan priority.
        priority: ScanPriority,
        /// The sender to push scan results to.
        sender: mpsc::UnboundedSender<BleResult>,
    },
}

impl Default for ScanState {
    fn default() -> Self {
        Self::Stopped
    }
}

/// Type alias for the L2CAP connector closure used in simulation.
pub type L2capConnector = Arc<
    dyn Fn(Identifier, u16) -> Result<Box<dyn L2capConnection>, L2capConnectionError> + Send + Sync,
>;

/// Type alias for the GATT connector closure used in simulation.
pub type GattConnector = Arc<
    dyn Fn(
            Identifier,
            mpsc::UnboundedSender<Result<GattClientEvent, GattError>>,
        ) -> Result<
            (
                mpsc::UnboundedSender<Result<GattServerEvent, GattError>>,
                Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
                Vec<GattService>,
            ),
            GattError,
        > + Send
        + Sync,
>;

/// Trait representing a virtual BLE device that can be registered in the environment.
pub trait VirtualBleDevice: BleApi + Send + Sync {
    /// Returns the unique u64 ID of this device.
    fn id(&self) -> u64;

    /// Returns a watch receiver for the advertising state.
    fn adv_state_rx(&self) -> watch::Receiver<AdvState>;

    /// Returns a watch receiver for the scanning state.
    fn scan_state_rx(&self) -> watch::Receiver<ScanState>;

    /// Sets the L2CAP connector callback on the device.
    fn set_l2cap_connector(&self, connector: L2capConnector);

    /// Returns the currently open L2CAP servers on the device, mapped by PSM.
    fn open_l2cap_servers(&self) -> HashMap<u16, mpsc::UnboundedSender<Box<dyn L2capConnection>>>;

    /// Sets the GATT connector callback on the device.
    fn set_gatt_connector(&self, connector: GattConnector);

    /// Returns the currently open GATT server's event queue and pending responses, if active.
    fn open_gatt_server(
        &self,
    ) -> Option<(
        mpsc::UnboundedSender<Result<GattServerEvent, GattError>>,
        Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
        Vec<GattService>,
    )>;

    /// Registers a connected GATT client's notification channel on the server device.
    fn register_gatt_client(
        &self,
        client_id: Identifier,
        tx: mpsc::UnboundedSender<Result<GattClientEvent, GattError>>,
    );
}

/// Trait defining the BLE simulation environment operations.
pub trait BleEnvironment: Send + Sync {
    /// Registers a VirtualBleDevice in the environment.
    fn register_device(&self, device: Arc<dyn VirtualBleDevice>);

    /// Unregisters a VirtualBleDevice from the environment.
    fn unregister_device(&self, id: u64);
}

/// Generates a unique Identifier for an advertising slot on a virtual BLE device.
pub(crate) fn make_identifier(device_id: u64, slot_index: u8) -> Identifier {
    #[cfg(all(target_vendor = "apple", not(feature = "jni")))]
    {
        let mut bytes = [0u8; 16];
        bytes[0..8].copy_from_slice(&device_id.to_be_bytes());
        bytes[8..16].copy_from_slice(&(slot_index as u64).to_be_bytes());
        Identifier::new(uuid::Uuid::from_bytes(bytes))
    }
    #[cfg(not(all(target_vendor = "apple", not(feature = "jni"))))]
    {
        let mut addr = [0u8; 6];
        let bytes = device_id.to_be_bytes();
        addr[0] = slot_index;
        addr[1..6].copy_from_slice(&bytes[3..8]);
        Identifier::new(crate::api::identifier::BleAddress::new(
            addr,
            crate::api::identifier::BleAddressType::Random,
        ))
    }
}
