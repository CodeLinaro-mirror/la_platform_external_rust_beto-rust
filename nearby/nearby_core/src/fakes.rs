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
// High-fidelity fakes for integration testing.
#[cfg(any(test, feature = "test-util"))]
pub mod medium;
#[cfg(any(test, feature = "test-util"))]
pub mod protocol;
#[cfg(any(test, feature = "test-util"))]
#[cfg(any(test, feature = "test-util"))]
pub mod virtual_env;
#[cfg(any(test, feature = "test-util"))]
use crate::discovery::{DeviceProperties, DeviceUniqueId, DiscoveredDeviceInfo};
use crate::medium::utils::AsyncWriter;
use crate::medium::{ConnectionMedium, MediumReader, MediumWriter, MockPhysicalSocket};
use crate::{DeviceInfo, DeviceType, NearbyDevice, ServiceId, VisibilityScope};
use ble::api::identifier::Identifier;
use identity_manager::types::StableDeviceId;
use std::collections::{HashMap, VecDeque};
use std::io::{Error, Read, Write};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;
pub fn presence_device_info(
    id: u128,
    service_id: ServiceId,
) -> (DeviceUniqueId, DiscoveredDeviceInfo) {
    let mut service_id_map = HashMap::new();
    service_id_map.insert(service_id, (vec![], None));
    let mut identity_map = HashMap::new();
    identity_map.insert(VisibilityScope::SelfScope, None);
    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new(id.to_be_bytes()));
    let device_info = DiscoveredDeviceInfo {
        device_properties: Some(DeviceProperties {
            device_name: format!("Device {id}"),
            form_factor: DeviceType::Unknown,
            device_image_url: None,
            is_device_name_truncated: false,
            service_id_de_capability_mapping: service_id_map,
            identity_handle_map: identity_map,
        }),
        connection_info_list: vec![],
    };
    (device_unique_id, device_info)
}
/// Creates a standard `NearbyDevice` for use in tests.
pub fn create_test_device() -> NearbyDevice {
    NearbyDevice {
        device_id: 0,
        device_info: DeviceInfo::Presence {
            name: "device".to_string(),
            is_name_truncated: false,
            image_url: None,
            device_type: DeviceType::Unknown,
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Everyone,
        },
    }
}
#[allow(dead_code)]
#[cfg(target_vendor = "apple")]
pub fn ble_identifier() -> Identifier {
    Identifier::new(uuid::Uuid::new_v4())
}
#[allow(dead_code)]
#[cfg(not(target_vendor = "apple"))]
pub fn ble_identifier() -> Identifier {
    Identifier::new(ble::api::identifier::BleAddress::new(
        [1, 2, 3, 4, 5, 6],
        ble::api::identifier::BleAddressType::Random,
    ))
}
pub enum MockReadResult {
    Data(Vec<u8>),
    Error(Error),
}
pub struct MockReader {
    results: VecDeque<MockReadResult>,
}
impl MockReader {
    pub fn new(results: Vec<MockReadResult>) -> Self {
        Self { results: results.into() }
    }
}
impl Read for MockReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.results.pop_front() {
            Some(MockReadResult::Data(data)) => {
                let len = std::cmp::min(buf.len(), data.len());
                buf[..len].copy_from_slice(&data[..len]);
                if data.len() > len {
                    let remaining_data = data[len..].to_vec();
                    self.results.push_front(MockReadResult::Data(remaining_data));
                }
                Ok(len)
            }
            Some(MockReadResult::Error(e)) => Err(e),
            None => Ok(0),
        }
    }
}
#[derive(Clone)]
pub struct MockWriter {
    data: Arc<Mutex<Vec<u8>>>,
    error_on_write: bool,
    error_on_flush: bool,
}
impl MockWriter {
    pub fn new(error_on_write: bool, error_on_flush: bool) -> Self {
        Self { data: Arc::new(Mutex::new(Vec::new())), error_on_write, error_on_flush }
    }
    pub fn written_data(&self) -> Vec<u8> {
        self.data.lock().unwrap().clone()
    }
}
impl Write for MockWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.error_on_write {
            return Err(Error::other("write error"));
        }
        self.data.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if self.error_on_flush {
            return Err(Error::other("flush error"));
        }
        Ok(())
    }
}
#[allow(dead_code)]
pub fn create_mock_socket() -> MockPhysicalSocket {
    let mut socket = MockPhysicalSocket::new();
    let data = b"some data".to_vec();
    let mock_reader = MockReader::new(vec![MockReadResult::Data(data.clone())]);
    let async_reader = crate::medium::utils::AsyncReader::new(Box::new(mock_reader));
    socket
        .expect_reader()
        .return_once(|| MediumReader(Arc::new(AsyncMutex::new(Box::new(async_reader)))));
    let mock_writer = MockWriter::new(false, false);
    let async_writer = AsyncWriter::new(Box::new(mock_writer));
    socket
        .expect_writer()
        .return_once(|| MediumWriter(Arc::new(AsyncMutex::new(Box::new(async_writer)))));
    socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    socket
}
pub mod simulator;
pub mod virtual_mediums;
