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
    ClientSideDataLinkState, ConnectedState, InitialState, SocketState, StateContext,
    StateOperation,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState,
};
use std::collections::HashMap;
use std::sync::Arc;

/// State active when a physical connection is established and the socket is available,
/// but the session manager has not yet provided a migration initiator.
pub struct LinkEstablishedState {
    context: Arc<StateContext>,
    constraints: ConnectionConstraints,
    connection_info_list: Vec<ConnectionInfo>,
    connection_id: ConnectionId,
    socket: ClientSocket,
    active_medium: ConnectionMedium,
    socket_state: SocketState,
    migration_initiator: Option<Box<dyn MediumMigrationInitiator>>,
}

impl LinkEstablishedState {
    /// Creates a new `LinkEstablishedState`.
    pub(in crate::session::data_link) fn new(
        context: Arc<StateContext>,
        constraints: ConnectionConstraints,
        connection_info_list: Vec<ConnectionInfo>,
        connection_id: ConnectionId,
        socket: ClientSocket,
        active_medium: ConnectionMedium,
    ) -> Self {
        Self {
            context,
            constraints,
            connection_info_list,
            connection_id,
            socket: socket.clone(),
            active_medium,
            socket_state: SocketState::Steady {
                socket: Some((connection_id, socket)),
                open_sockets: vec![connection_id],
                error: None,
            },
            migration_initiator: None,
        }
    }
}

impl ClientSideDataLinkState for LinkEstablishedState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::LinkEstablished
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
        self
    }

    fn notify_client_side_socket_state_change(
        self: Box<Self>,
        connection_id: ConnectionId,
        state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState> {
        if connection_id == self.connection_id {
            let error = match state {
                SessionActivityState::Active => {
                    return self;
                }
                SessionActivityState::Inactive => DataLinkError::ConnectionAborted,
                SessionActivityState::Broken => DataLinkError::ConnectionFailure(
                    "Socket broken during session establishment".to_string(),
                ),
            };
            Box::new(InitialState::new_with_optional_error(self.context.clone(), Some(error)))
        } else {
            self
        }
    }

    fn set_migration_initiator(
        self: Box<Self>,
        initiator: Arc<dyn MediumMigrationInitiator>,
    ) -> Box<dyn ClientSideDataLinkState> {
        let mut sockets = HashMap::new();
        let _ = sockets.insert(self.connection_id, self.socket.clone());
        let constraints = self.constraints;
        let connected = Box::new(ConnectedState::new(
            self.context.clone(),
            constraints,
            self.connection_info_list.clone(),
            initiator,
            sockets,
            self.connection_id,
            self.active_medium,
        ));
        connected.update_connection_constraints(constraints)
    }

    fn disconnect(self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        Box::new(InitialState::new_with_connection_info(
            self.context.clone(),
            self.connection_info_list.clone(),
        ))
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
        None
    }

    fn needs_adhoc_wifi(&self) -> bool {
        false
    }

    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}
