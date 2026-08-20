// Copyright 2026 Google LLC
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

use crate::medium::{ConnectionInfo, ConnectionMedium};
use crate::session::data_link::state::{
    ClientSideDataLinkState, InitialState, LinkEstablishedState, SocketState, StateContext,
    StateOperation,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState, UdpClientSocket,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// State representing an ongoing connection attempt for a client-side data link.
pub struct ConnectingState {
    pub(super) context: Arc<StateContext>,
    pub(super) constraints: ConnectionConstraints,
    pub(super) connection_info_list: Vec<ConnectionInfo>,
    pub(super) chosen_info: ConnectionInfo,
    pub(super) cancellation_token: CancellationToken,
    pub(super) active_medium: ConnectionMedium,
    pub(super) socket_state: SocketState,
    pub(super) pending_op: Option<StateOperation>,
}

impl ConnectingState {
    /// Creates a new `ConnectingState`.
    pub(in crate::session::data_link) fn new(
        context: Arc<StateContext>,
        constraints: ConnectionConstraints,
        connection_info_list: Vec<ConnectionInfo>,
        chosen_info: ConnectionInfo,
        cancellation_token: CancellationToken,
        active_medium: ConnectionMedium,
    ) -> Self {
        Self {
            context,
            constraints,
            connection_info_list,
            chosen_info,
            cancellation_token,
            active_medium,
            socket_state: SocketState::Transient,
            pending_op: None,
        }
    }
}

impl ClientSideDataLinkState for ConnectingState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::Connecting
    }

    fn update_connection_constraints(
        mut self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.constraints = constraints;
        self
    }

    fn connection_info_list_update(
        mut self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.connection_info_list = info_list;
        let best_info = StateContext::find_best_connection_info(&self.connection_info_list);

        if let Some(ConnectionInfo::Udp { ip_addr, port }) = best_info {
            if !matches!(self.chosen_info, ConnectionInfo::Udp { .. }) {
                let remote_addr = std::net::SocketAddr::new(ip_addr, port);
                let local_addr = std::net::SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                    0,
                );

                if let Ok(udp_socket) =
                    self.context.io_context.network_io().bind_and_connect(local_addr, remote_addr)
                {
                    // UDP socket connection succeeded! Cancel the active BLE connection attempt!
                    self.cancellation_token.cancel();

                    let client_socket = ClientSocket::Udp(UdpClientSocket::new(
                        udp_socket,
                        ConnectionMedium::WifiLan,
                        None,
                    ));
                    let connection_id = self
                        .context
                        .next_connection_id
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

                    return Box::new(LinkEstablishedState::new(
                        self.context.clone(),
                        self.constraints,
                        self.connection_info_list.clone(),
                        connection_id,
                        client_socket,
                        ConnectionMedium::WifiLan,
                    ));
                }
                // If UDP connection fails, we do nothing and let BLE connection attempt continue!
            }
        }
        self
    }

    fn notify_client_side_socket_state_change(
        self: Box<Self>,
        _socket_id: ConnectionId,
        _state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState> {
        self
    }

    fn set_migration_initiator(
        self: Box<Self>,
        _initiator: Arc<dyn MediumMigrationInitiator>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self
    }

    fn disconnect(self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        self.cancellation_token.cancel();
        Box::new(InitialState::new_with_connection_info(
            self.context.clone(),
            self.connection_info_list.clone(),
        ))
    }

    fn on_socket_created(
        self: Box<Self>,
        socket_id: ConnectionId,
        socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState> {
        Box::new(LinkEstablishedState::new(
            self.context.clone(),
            self.constraints,
            self.connection_info_list.clone(),
            socket_id,
            socket,
            self.active_medium,
        ))
    }

    fn on_socket_creation_failed(
        self: Box<Self>,
        _socket_id: ConnectionId,
        e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState> {
        log::warn!(
            "ConnectingState::on_socket_creation_failed for {:?}: {e:?}. Pruning candidate and advancing.",
            self.chosen_info
        );
        let is_chosen_ble = matches!(
            self.chosen_info.medium(),
            ConnectionMedium::BleL2cap | ConnectionMedium::BleGatt
        );
        let remaining_info_list: Vec<ConnectionInfo> = self
            .connection_info_list
            .into_iter()
            .filter(|info| {
                // If the failed medium was BLE (L2CAP or GATT), skip BLE altogether.
                // Both L2CAP and GATT use the same underlying physical BLE radio;
                // if the controller is busy or timed out, trying GATT will fail ~99%
                // of the time and waste another 2 seconds of radio time.
                if is_chosen_ble {
                    !matches!(info.medium(), ConnectionMedium::BleL2cap | ConnectionMedium::BleGatt)
                } else {
                    info != &self.chosen_info
                }
            })
            .collect();
        if remaining_info_list.is_empty() {
            Box::new(InitialState::new_with_optional_error(self.context.clone(), Some(e)))
        } else {
            Box::new(InitialState::new_with_connection_info(
                self.context.clone(),
                remaining_info_list,
            ))
            .update_connection_constraints(self.constraints)
        }
    }

    fn active_socket_state(&self) -> SocketState {
        self.socket_state.clone()
    }

    fn take_pending_operation(&mut self) -> Option<StateOperation> {
        self.pending_op.take()
    }

    fn needs_adhoc_wifi(&self) -> bool {
        false
    }

    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}
