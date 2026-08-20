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

use crate::medium::ConnectionInfo;
use crate::session::data_link::state::{
    ClientSideDataLinkState, ConnectingState, LinkEstablishedState, SocketState, StateContext,
    StateOperation,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState, UdpClientSocket,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// The initial state of the client-side data link before any connection is established.
pub(in crate::session::data_link) struct InitialState {
    context: Arc<StateContext>,
    constraints: Option<ConnectionConstraints>,
    connection_info_list: Vec<ConnectionInfo>,
    socket_state: SocketState,
    pending_op: Option<StateOperation>,
}

impl InitialState {
    /// Creates a new `InitialState` with the shared `StateContext`.
    pub(in crate::session::data_link) fn new(context: Arc<StateContext>) -> Self {
        Self::new_with_optional_error(context, None)
    }

    /// Creates a new `InitialState` with a pre-populated connection_info_list.
    pub(super) fn new_with_connection_info(
        context: Arc<StateContext>,
        connection_info_list: Vec<ConnectionInfo>,
    ) -> Self {
        Self {
            context,
            constraints: None,
            connection_info_list,
            socket_state: SocketState::Steady { socket: None, open_sockets: vec![], error: None },
            pending_op: None,
        }
    }

    /// Creates a new `InitialState` with a pre-populated `SocketState`.
    pub(super) fn new_with_optional_error(
        context: Arc<StateContext>,
        e: Option<DataLinkError>,
    ) -> Self {
        Self {
            context,
            constraints: None,
            connection_info_list: vec![],
            socket_state: SocketState::Steady { socket: None, open_sockets: vec![], error: e },
            pending_op: None,
        }
    }
}

impl ClientSideDataLinkState for InitialState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::Initial
    }

    fn update_connection_constraints(
        mut self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.constraints = Some(constraints);
        log::info!(
            "InitialState::update_connection_constraints called, constraints={:?}",
            self.constraints
        );

        if self.connection_info_list.is_empty() {
            if !matches!(self.socket_state, SocketState::Steady { error: Some(_), .. }) {
                self.socket_state = SocketState::Transient;
            }
            return self;
        }

        let best_info = StateContext::find_best_connection_info(&self.connection_info_list);
        log::info!("InitialState::update_connection_constraints best_info={best_info:?}");

        match best_info {
            Some(ConnectionInfo::Udp { ip_addr, port }) => {
                let remote_addr = std::net::SocketAddr::new(ip_addr, port);
                let local_addr = std::net::SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                    0,
                );

                match self.context.io_context.network_io().bind_and_connect(local_addr, remote_addr)
                {
                    Ok(udp_socket) => {
                        let client_socket = ClientSocket::Udp(UdpClientSocket::new(
                            udp_socket,
                            crate::medium::ConnectionMedium::WifiLan,
                            None,
                        ));
                        let connection_id = self
                            .context
                            .next_connection_id
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

                        Box::new(LinkEstablishedState::new(
                            self.context.clone(),
                            constraints,
                            self.connection_info_list.clone(),
                            connection_id,
                            client_socket,
                            crate::medium::ConnectionMedium::WifiLan,
                        ))
                    }
                    Err(e) => {
                        self.socket_state = SocketState::Steady {
                            socket: None,
                            open_sockets: vec![],
                            error: Some(DataLinkError::ConnectionFailure(e.to_string())),
                        };
                        self
                    }
                }
            }
            Some(info) => {
                let connection_id = self
                    .context
                    .next_connection_id
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let cancel_token = CancellationToken::new();
                let op = StateOperation::ConnectDirectly {
                    connection_id,
                    connection_info: info.clone(),
                    cancellation_token: cancel_token.clone(),
                };
                let medium = info.medium();
                let mut next = Box::new(ConnectingState::new(
                    self.context.clone(),
                    constraints,
                    self.connection_info_list.clone(),
                    info,
                    cancel_token,
                    medium,
                ));
                next.pending_op = Some(op);
                next
            }
            None => {
                self.socket_state = SocketState::Steady {
                    socket: None,
                    open_sockets: vec![],
                    error: Some(DataLinkError::ConnectionFailure(
                        "No supported connection medium found".to_string(),
                    )),
                };
                self
            }
        }
    }

    fn connection_info_list_update(
        mut self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.connection_info_list = info_list;
        log::info!(
            "InitialState::connection_info_list_update called, constraints={:?}, info_list={:?}",
            self.constraints,
            self.connection_info_list
        );

        if let Some(constraints) = self.constraints {
            self.update_connection_constraints(constraints)
        } else {
            self
        }
    }

    fn notify_client_side_socket_state_change(
        self: Box<Self>,
        _connection_id: ConnectionId,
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
        self
    }

    fn on_socket_created(
        self: Box<Self>,
        _connection_id: ConnectionId,
        _socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState> {
        self
    }

    fn on_socket_creation_failed(
        self: Box<Self>,
        _connection_id: ConnectionId,
        _e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState> {
        self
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
