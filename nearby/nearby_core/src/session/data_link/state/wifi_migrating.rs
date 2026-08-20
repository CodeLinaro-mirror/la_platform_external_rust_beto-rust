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
    SocketState, StateContext, StateOperation,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState,
};
use rand::random;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// State active during high-bandwidth migration negotiation to Wi-Fi Direct.
pub(in crate::session::data_link) struct WifiMigratingState {
    active_ctx: ActiveLinkContext,
    socket_state: SocketState,
    cancellation_token: CancellationToken,
    pending_op: Option<StateOperation>,
    target_connection_id: ConnectionId,
}

impl WifiMigratingState {
    /// Creates a new `WifiMigratingState` directly from an existing `ActiveLinkContext`.
    pub(in crate::session::data_link) fn new_with_context(active_ctx: ActiveLinkContext) -> Self {
        let connection_id =
            active_ctx.context.next_connection_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let cancel_token = CancellationToken::new();

        let nonce: i64 = random();
        let initiator = active_ctx.migration_initiator.clone();
        let prefers_group_owner = active_ctx.constraints.expect_concurrent_sessions();

        Self {
            active_ctx,
            socket_state: SocketState::Transient,
            cancellation_token: cancel_token.clone(),
            pending_op: Some(StateOperation::NegotiateAdhocWifi {
                initiator,
                connection_id,
                nonce,
                prefers_group_owner,
                cancellation_token: cancel_token,
            }),
            target_connection_id: connection_id,
        }
    }
}

impl ClientSideDataLinkState for WifiMigratingState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::WifiMigrating
    }

    fn update_connection_constraints(
        mut self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        if self.active_ctx.constraints != constraints {
            self.active_ctx.constraints = constraints;
            self.active_ctx.reset_migration_failures();
        }

        let has_mdns =
            StateContext::find_best_connection_info(&self.active_ctx.connection_info_list)
                .map(|info| matches!(info, ConnectionInfo::Udp { .. }))
                .unwrap_or(false);

        if constraints == ConnectionConstraints::LowBandwidth
            || (has_mdns && !constraints.is_bulk_transfer())
        {
            self.cancellation_token.cancel();
            let connected = Box::new(ConnectedState::new_with_context(self.active_ctx.clone()));
            connected.update_connection_constraints(constraints)
        } else {
            self
        }
    }

    fn connection_info_list_update(
        mut self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.active_ctx.connection_info_list = info_list;
        let current_constraints = self.active_ctx.constraints;
        self.update_connection_constraints(current_constraints)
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
        if self.target_connection_id != connection_id {
            log::warn!("WifiMigratingState: received on_socket_created for connection_id={} which does not match target_connection_id={}", connection_id, self.target_connection_id);
            return self;
        }
        log::info!(
            "WifiMigratingState: socket created successfully for connection_id={}, medium={:?}",
            connection_id,
            socket.medium()
        );
        self.active_ctx.insert_socket(connection_id, socket.clone());
        let medium = socket.medium();
        self.active_ctx.set_active_socket(connection_id, medium);
        Box::new(ConnectedState::new_with_context(self.active_ctx.clone()))
    }

    fn on_socket_creation_failed(
        mut self: Box<Self>,
        connection_id: ConnectionId,
        e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState> {
        if self.target_connection_id != connection_id {
            log::warn!("WifiMigratingState: received on_socket_creation_failed for connection_id={} which does not match target_connection_id={}", connection_id, self.target_connection_id);
            return self;
        }
        log::error!("WifiMigratingState: socket creation failed for connection_id={connection_id}, error={e:?}, falling back to low-bandwidth");
        self.active_ctx.record_migration_failure(MigrationPath::AdhocWifi);

        let is_ble = matches!(
            self.active_ctx.active_medium(),
            ConnectionMedium::BleL2cap | ConnectionMedium::BleGatt
        );
        let constraints_not_met =
            matches!(self.active_ctx.constraints, ConnectionConstraints::HighBandwidth { .. });

        if is_ble && constraints_not_met {
            Box::new(ConnectedState::new_with_optional_error(self.active_ctx.clone(), Some(e)))
        } else {
            Box::new(ConnectedState::new_with_context(self.active_ctx.clone()))
        }
    }

    fn active_socket_state(&self) -> SocketState {
        self.socket_state.clone()
    }

    fn take_pending_operation(&mut self) -> Option<StateOperation> {
        self.pending_op.take()
    }

    fn needs_adhoc_wifi(&self) -> bool {
        self.active_ctx.constraints.is_bulk_transfer()
    }

    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}
