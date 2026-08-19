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

use crate::medium::adhoc_network::AdhocNetworkManager;
use crate::medium::{ConnectionInfo, IncomingConnectionListener, MediumManager};
use crate::session::data_link::link_impl::DataLinkImpl;
use crate::session::data_link::{
    DataLinkFactory, DeviceDataLink, MediumMigrationInitiator, MediumMigrationResponder,
};
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use unified_protocol_common::IOContext;

/// Concrete implementation of the `DataLinkFactory` trait.
#[allow(dead_code)]
pub(crate) struct DataLinkFactoryImpl {
    medium_manager: Arc<dyn MediumManager>,
    adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    io_context: IOContext,
    incoming_connection_receiver: Option<mpsc::Receiver<Box<dyn IncomingConnectionListener>>>,
    temp_session_id_sender: mpsc::Sender<BroadcastSessionId>,
    temp_session_id_receiver: Option<mpsc::Receiver<BroadcastSessionId>>,
    broadcast_server_socket_monitoring_task: JoinHandle<()>,
}

impl Drop for DataLinkFactoryImpl {
    fn drop(&mut self) {
        self.broadcast_server_socket_monitoring_task.abort();
    }
}

impl DataLinkFactoryImpl {
    /// Creates a new `DataLinkFactoryImpl` instance.
    pub(in crate::session) fn new(
        medium_manager: Arc<dyn MediumManager>,
        io_context: IOContext,
    ) -> Self {
        let adhoc_network_manager = medium_manager.adhoc_network_manager();

        let (incoming_tx, incoming_rx) = mpsc::channel(128);
        let (temp_session_tx, temp_session_rx) = mpsc::channel(128);

        let medium_manager_clone = medium_manager.clone();
        let incoming_tx_clone = incoming_tx.clone();

        // Merge incoming connection events from standard hardware mediums (e.g., BLE L2CAP)
        let broadcast_server_socket_monitoring_task = tokio::spawn(async move {
            if let Ok(mut rx) = medium_manager_clone.active_server_sockets() {
                while let Some(listener) = rx.recv().await {
                    let _ = incoming_tx_clone.send(listener).await;
                }
            }
        });

        Self {
            medium_manager,
            adhoc_network_manager,
            io_context,
            incoming_connection_receiver: Some(incoming_rx),
            temp_session_id_sender: temp_session_tx,
            temp_session_id_receiver: Some(temp_session_rx),
            broadcast_server_socket_monitoring_task,
        }
    }
}

#[async_trait]
impl DataLinkFactory for DataLinkFactoryImpl {
    fn create(
        &self,
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
        migration_initiator: Box<dyn MediumMigrationInitiator>,
        migration_responder: Box<dyn MediumMigrationResponder>,
    ) -> Box<dyn DeviceDataLink> {
        Box::new(DataLinkImpl::<crate::session::data_link::state::DefaultStateFactory>::new(
            self.medium_manager.clone(),
            self.adhoc_network_manager.clone(),
            connection_info_list_observer,
            migration_initiator,
            migration_responder,
            self.temp_session_id_sender.clone(),
            self.io_context.clone(),
        ))
    }

    fn take_incoming_connection_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<Box<dyn IncomingConnectionListener>>> {
        self.incoming_connection_receiver.take()
    }

    fn take_temp_session_id_receiver(&mut self) -> Option<mpsc::Receiver<BroadcastSessionId>> {
        self.temp_session_id_receiver.take()
    }
}
