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

//! This module handles the connection logic for the various mediums.
//!
//! It provides a `ConnectionState` struct that manages the connection process
//! for different `ConnectionInfo` types. For BLE connections, it uses a
//! `BleConnection` struct to handle the specifics of L2CAP connections.

use crate::medium::manager::sockets::gatt_socket::GattClientSocket;
use crate::medium::manager::sockets::l2cap_socket::L2capSocket;
use crate::medium::utils::run_blocking_cancelable;
use crate::medium::{
    nfc::NfcProvider, ConnectionMedium, MediumConnectionRequest, MediumError, PhysicalSocket,
};
use ble::api::identifier::Identifier;
use ble::api::{BleApi, GattClient, L2capConnection};
use std::io::ErrorKind;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// Manages the connection state for all mediums.
///
/// This struct is the entry point for connection requests. It delegates
/// connection requests to the appropriate medium-specific connection manager.
pub(super) struct ConnectionState {
    ble_connection: AsyncMutex<BleConnection>,
    nfc_connection: AsyncMutex<NfcConnection>,
}

impl ConnectionState {
    /// Creates a new `ConnectionState`.
    pub(super) fn new(
        ble_api: Arc<dyn BleApi>,
        nfc_provider: Option<Arc<dyn NfcProvider>>,
    ) -> Self {
        Self {
            ble_connection: AsyncMutex::new(BleConnection::new(ble_api)),
            nfc_connection: AsyncMutex::new(NfcConnection::new(nfc_provider)),
        }
    }

    pub(super) async fn connect(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        match connection_request {
            MediumConnectionRequest::BleL2cap { identifier, psm } => {
                self.ble_connection
                    .lock()
                    .await
                    .l2cap_connect(identifier, psm, cancellation_token)
                    .await
            }
            MediumConnectionRequest::BleGatt { identifier } => {
                self.ble_connection.lock().await.gatt_connect(identifier, cancellation_token).await
            }
            MediumConnectionRequest::Nfc => {
                self.nfc_connection.lock().await.nfc_connect(cancellation_token).await
            }
            MediumConnectionRequest::WifiAware { .. } => {
                Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiAware))
            }
        }
    }
}

/// Manages BLE connections.
///
/// This struct is responsible for initiating and managing BLE L2CAP and GATT connections.
/// It uses a cancelable blocking task to handle the connection process, ensuring
/// the async runtime is not blocked.
pub(super) struct BleConnection {
    /// The BLE API interface.
    ble: Arc<dyn BleApi>,
}

impl BleConnection {
    /// Creates a new `BleConnection` instance.
    pub(super) fn new(ble: Arc<dyn BleApi>) -> Self {
        Self { ble }
    }

    pub(super) async fn l2cap_connect(
        &self,
        identifier: Identifier,
        psm: u16,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        let ble_api = self.ble.clone();
        let connection_op = move || ble_api.connect_to_ble_l2cap_server(identifier, psm);
        let close_op = |connection: Box<dyn L2capConnection>| connection.close();
        let result = run_blocking_cancelable(connection_op, close_op, cancellation_token)
            .await
            .map_err(|e| {
                if e.kind() == ErrorKind::ConnectionAborted {
                    MediumError::OperationCancelled
                } else {
                    MediumError::ConnectionFailed(format!("BLE L2CAP connect failed: {e}"))
                }
            })?;

        Ok(Box::new(L2capSocket::new(result)))
    }

    async fn gatt_connect(
        &self,
        identifier: Identifier,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        let ble_api = self.ble.clone();

        // Connect to GATT server
        let mut gatt_client_box: Box<dyn GattClient> = run_blocking_cancelable(
            move || ble_api.connect_gatt(identifier),
            #[allow(clippy::let_underscore_future)]
            |client: Box<dyn GattClient>| {
                let _ = tokio::spawn(async move { client.disconnect().await });
            },
            cancellation_token.clone(),
        )
        .await
        .map_err(|e| {
            if e.kind() == ErrorKind::ConnectionAborted {
                MediumError::OperationCancelled
            } else {
                MediumError::ConnectionFailed(format!("GATT connect failed: {e}"))
            }
        })?;
        log::info!("Connected to GATT server for {identifier:?}");
        let mut event_receiver = gatt_client_box.event().map_err(|e| {
            MediumError::ConnectionFailed(format!("Failed to get GATT client event stream: {e}"))
        })?;
        let gatt_client: Arc<dyn GattClient> = Arc::from(gatt_client_box);
        // Assuming service discovery is done by the platform when gatt_client is created.
        let socket = Arc::new(GattClientSocket::new(gatt_client.clone())?);
        let socket_clone = socket.clone();
        let event_handle = tokio::spawn(async move {
            while let Some(event_result) = event_receiver.recv().await {
                match event_result {
                    Ok(event) => {
                        socket_clone.handle_gatt_client_event(event).await;
                    }
                    Err(e) => {
                        log::error!("Error in GATT client event stream for {identifier:?}: {e:?}");
                        break;
                    }
                }
            }
            log::info!("GATT client event loop ended for {identifier:?}");
        });
        socket.set_event_task(event_handle);

        Ok(Box::new(socket))
    }
}

/// Manages NFC connections.
pub(super) struct NfcConnection {
    nfc_provider: Option<Arc<dyn NfcProvider>>,
}

impl NfcConnection {
    pub(super) fn new(nfc_provider: Option<Arc<dyn NfcProvider>>) -> Self {
        Self { nfc_provider }
    }

    pub(super) async fn nfc_connect(
        &self,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        let provider = self
            .nfc_provider
            .as_ref()
            .ok_or(MediumError::UnsupportedMedium(crate::medium::ConnectionMedium::Nfc))?;

        // TODO: Pass actual AID if needed.
        let session = provider
            .start_initiator(&[])
            .await
            .map_err(|e| MediumError::ConnectionFailed(format!("NFC connect failed: {e:?}")))?;

        // Note: NfcSession needs to be adapted to PhysicalSocket. We will implement this adapter next.
        Ok(Box::new(crate::medium::manager::sockets::nfc_socket::NfcSocketAdapter::new(session)))
    }
}
