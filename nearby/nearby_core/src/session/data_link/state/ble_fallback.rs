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
    ActiveLinkContext, ClientSideDataLinkState, ConnectedState, InitialState, MigrationPath,
    SocketState, StateOperation,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// State active when high-bandwidth upgrades fail and we establish a low-power BLE fallback link.
pub(in crate::session::data_link) struct BleFallbackState {
    active_ctx: ActiveLinkContext,
    chosen_info: ConnectionInfo,
    cancellation_token: CancellationToken,
    socket_state: SocketState,
    pending_op: Option<StateOperation>,
    target_connection_id: ConnectionId,
}

impl BleFallbackState {
    /// Creates a new `BleFallbackState` directly from an existing `ActiveLinkContext`.
    pub(in crate::session::data_link) fn new_with_context(
        active_ctx: ActiveLinkContext,
        chosen_info: ConnectionInfo,
    ) -> Self {
        let connection_id =
            active_ctx.context.next_connection_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let cancel_token = CancellationToken::new();
        let op = StateOperation::ConnectDirectly {
            connection_id,
            connection_info: chosen_info.clone(),
            cancellation_token: cancel_token.clone(),
        };

        Self {
            active_ctx,
            chosen_info,
            cancellation_token: cancel_token,
            socket_state: SocketState::Transient,
            pending_op: Some(op),
            target_connection_id: connection_id,
        }
    }
    fn check_and_switch(self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        if matches!(self.active_ctx.constraints, ConnectionConstraints::HighBandwidth { .. })
            || self
                .active_ctx
                .connection_info_list
                .iter()
                .any(|c| c.medium() == ConnectionMedium::WifiLan)
        {
            self.cancellation_token.cancel();
            let constraints = self.active_ctx.constraints;
            return Box::new(ConnectedState::new_with_context(self.active_ctx.clone()))
                .update_connection_constraints(constraints);
        }
        self
    }
}

impl ClientSideDataLinkState for BleFallbackState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::BleFallback
    }

    fn update_connection_constraints(
        mut self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        if self.active_ctx.constraints != constraints {
            self.active_ctx.constraints = constraints;
            self.active_ctx.reset_migration_failures();
        }
        self.check_and_switch()
    }

    fn connection_info_list_update(
        mut self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.active_ctx.connection_info_list = info_list;
        self.check_and_switch()
    }

    fn notify_client_side_socket_state_change(
        mut self: Box<Self>,
        connection_id: ConnectionId,
        state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState> {
        if state == SessionActivityState::Broken {
            if let Some(new_state) = self.active_ctx.handle_socket_broken(connection_id) {
                self.cancellation_token.cancel();
                return new_state;
            }
        }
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
            self.active_ctx.context.clone(),
            self.active_ctx.connection_info_list.clone(),
        ))
    }

    fn on_socket_created(
        mut self: Box<Self>,
        connection_id: ConnectionId,
        socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState> {
        if connection_id != self.target_connection_id {
            return self;
        }

        self.active_ctx.insert_socket(connection_id, socket.clone());
        let medium = socket.medium();
        self.active_ctx.set_active_socket(connection_id, medium);
        Box::new(ConnectedState::new_with_context(self.active_ctx.clone()))
    }

    fn on_socket_creation_failed(
        mut self: Box<Self>,
        connection_id: ConnectionId,
        _e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState> {
        if connection_id != self.target_connection_id {
            return self;
        }
        self.active_ctx.record_migration_failure(MigrationPath::BleFallback);
        // Fall back to the active connected state cleanly (e.g. keeping existing Wi-Fi connection)
        Box::new(ConnectedState::new_with_context(self.active_ctx.clone()))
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
