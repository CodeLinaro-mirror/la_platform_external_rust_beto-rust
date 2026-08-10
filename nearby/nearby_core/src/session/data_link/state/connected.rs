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
    check_migration, ActiveLinkContext, ActiveSockets, BleFallbackState, ClientSideDataLinkState,
    InitialState, MigrationDecision, MigrationPath, SocketState, StateContext, StateOperation,
    WifiMigratingState,
};
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState, UdpClientSocket,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// State active when the physical connection is established and active socket is fully operational,
/// capable of executing migrations or fallbacks.
pub(in crate::session::data_link) struct ConnectedState {
    active_ctx: ActiveLinkContext,
    socket_state: SocketState,
    pending_op: Option<StateOperation>,
    transition_target: Option<MigrationDecision>,
}

impl ConnectedState {
    /// Creates a new `ConnectedState` from separate context fields.
    pub(super) fn new(
        context: Arc<StateContext>,
        constraints: ConnectionConstraints,
        connection_info_list: Vec<ConnectionInfo>,
        migration_initiator: Arc<dyn MediumMigrationInitiator>,
        sockets: HashMap<ConnectionId, ClientSocket>,
        active_socket_id: ConnectionId,
        active_medium: ConnectionMedium,
    ) -> Self {
        let active_socket = sockets.get(&active_socket_id).cloned();
        let open_sockets = sockets.keys().cloned().collect::<Vec<_>>();
        let active_sockets = ActiveSockets::new(sockets, active_socket_id, active_medium);
        let active_ctx = ActiveLinkContext::new(
            context,
            constraints,
            connection_info_list,
            migration_initiator,
            active_sockets,
        );
        Self {
            active_ctx,
            socket_state: SocketState::Steady {
                socket: active_socket.map(|s| (active_socket_id, s)),
                open_sockets,
                error: None,
            },
            pending_op: None,
            transition_target: None,
        }
    }

    /// Creates a new `ConnectedState` directly from an existing `ActiveLinkContext`.
    pub(in crate::session::data_link) fn new_with_context(active_ctx: ActiveLinkContext) -> Self {
        Self::new_with_optional_error(active_ctx, None)
    }

    pub(super) fn new_with_optional_error(
        active_ctx: ActiveLinkContext,
        error: Option<DataLinkError>,
    ) -> Self {
        let active_socket = active_ctx.sockets().get(&active_ctx.active_connection_id()).cloned();
        let connection_id = active_ctx.active_connection_id();
        let open_sockets = active_ctx.sockets().keys().cloned().collect::<Vec<_>>();
        Self {
            active_ctx,
            socket_state: SocketState::Steady {
                socket: active_socket.map(|s| (connection_id, s)),
                open_sockets,
                error,
            },
            pending_op: None,
            transition_target: None,
        }
    }

    pub(in crate::session::data_link) fn check_and_apply_migration(&mut self) {
        let has_wifi_lan =
            self.active_ctx.sockets().values().any(|s| s.medium() == ConnectionMedium::WifiLan);

        if !has_wifi_lan {
            let best_info =
                StateContext::find_best_connection_info(&self.active_ctx.connection_info_list);
            if let Some(ConnectionInfo::Udp { ip_addr, port }) = best_info {
                let remote_addr = std::net::SocketAddr::new(ip_addr, port);
                let local_addr = std::net::SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                    0,
                );

                match self
                    .active_ctx
                    .context
                    .io_context
                    .network_io()
                    .bind_and_connect(local_addr, remote_addr)
                {
                    Ok(udp_socket) => {
                        let client_socket = ClientSocket::Udp(UdpClientSocket::new(
                            udp_socket,
                            ConnectionMedium::WifiLan,
                            None,
                        ));
                        let connection_id = self
                            .active_ctx
                            .context
                            .next_connection_id
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        self.active_ctx.insert_socket(connection_id, client_socket);
                    }
                    Err(_) => {
                        // Prune stale UDP connection info immediately to break dynamic retry hot-loops!
                        self.active_ctx
                            .connection_info_list
                            .retain(|c| !matches!(c, ConnectionInfo::Udp { .. }));
                    }
                }
            }
        }

        let mut decision = check_migration(
            self.active_ctx.constraints,
            self.active_ctx.active_medium(),
            self.active_ctx.sockets(),
        );
        log::info!(
            "check_migration returned decision={:?} for constraints={:?}",
            decision,
            self.active_ctx.constraints
        );

        // Prevent infinite retry loops on failed migration paths
        if let MigrationDecision::MigrateToAdhocWifi = decision {
            if self.active_ctx.is_migration_path_disabled(MigrationPath::AdhocWifi) {
                log::info!("Migration path AdhocWifi is disabled, staying");
                decision = MigrationDecision::Stay;
            }
        }
        if let MigrationDecision::FallbackToBle = decision {
            if self.active_ctx.is_migration_path_disabled(MigrationPath::BleFallback) {
                log::info!("Migration path BleFallback is disabled, staying");
                decision = MigrationDecision::Stay;
            }
        }

        match decision {
            MigrationDecision::Stay => {}
            MigrationDecision::SwitchActiveSocket(connection_id, medium) => {
                self.active_ctx.set_active_socket(connection_id, medium);
                let active_socket = self.active_ctx.sockets().get(&connection_id).cloned();
                let open_sockets = self.active_ctx.sockets().keys().cloned().collect::<Vec<_>>();
                self.socket_state = SocketState::Steady {
                    socket: active_socket.map(|s| (connection_id, s)),
                    open_sockets,
                    error: None,
                };
            }
            MigrationDecision::MigrateToAdhocWifi => {
                self.transition_target = Some(MigrationDecision::MigrateToAdhocWifi);
            }
            MigrationDecision::FallbackToBle => {
                self.transition_target = Some(MigrationDecision::FallbackToBle);
            }
        }
    }

    fn apply_transition(mut self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        self.check_and_apply_migration();

        if let Some(target) = self.transition_target.take() {
            match target {
                MigrationDecision::MigrateToAdhocWifi => {
                    Box::new(WifiMigratingState::new_with_context(self.active_ctx.clone()))
                }
                MigrationDecision::FallbackToBle => {
                    let best_ble = self
                        .active_ctx
                        .connection_info_list
                        .iter()
                        .find(|i| matches!(i, ConnectionInfo::BleL2cap { .. }))
                        .or_else(|| {
                            self.active_ctx
                                .connection_info_list
                                .iter()
                                .find(|i| matches!(i, ConnectionInfo::BleGatt { .. }))
                        })
                        .cloned();
                    if let Some(chosen_info) = best_ble {
                        Box::new(BleFallbackState::new_with_context(
                            self.active_ctx.clone(),
                            chosen_info,
                        ))
                    } else {
                        self.pending_op = Some(StateOperation::NotifyBroadcast {
                            initiator: self.active_ctx.migration_initiator.clone(),
                            cancellation_token: CancellationToken::new(),
                        });
                        self
                    }
                }
                _ => self,
            }
        } else {
            self
        }
    }
}

impl ClientSideDataLinkState for ConnectedState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::Connected
    }

    fn update_connection_constraints(
        mut self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        if self.active_ctx.constraints != constraints {
            self.active_ctx.constraints = constraints;
            self.active_ctx.reset_migration_failures();
        }
        {
            log::info!(
                "ConnectedState::update_connection_constraints: constraints={:?}",
                self.active_ctx.constraints
            );
            self.apply_transition()
        }
    }

    fn connection_info_list_update(
        mut self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.active_ctx.connection_info_list = info_list;
        {
            log::info!(
                "ConnectedState::update_connection_constraints: constraints={:?}",
                self.active_ctx.constraints
            );
            self.apply_transition()
        }
    }

    fn notify_client_side_socket_state_change(
        mut self: Box<Self>,
        socket_id: ConnectionId,
        state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState> {
        if matches!(state, SessionActivityState::Broken) {
            if let Some(new_state) = self.active_ctx.handle_socket_broken(socket_id) {
                return new_state;
            }
            self
        } else {
            self
        }
    }

    fn set_migration_initiator(
        mut self: Box<Self>,
        initiator: Arc<dyn MediumMigrationInitiator>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.active_ctx.migration_initiator = initiator;
        self
    }

    fn disconnect(self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        Box::new(InitialState::new_with_connection_info(
            self.active_ctx.context.clone(),
            self.active_ctx.connection_info_list.clone(),
        ))
    }

    fn on_socket_created(
        self: Box<Self>,
        _socket_id: ConnectionId,
        _socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState> {
        self
    }

    fn on_socket_creation_failed(
        self: Box<Self>,
        _socket_id: ConnectionId,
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
        self.active_ctx.constraints.is_bulk_transfer()
    }

    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}
