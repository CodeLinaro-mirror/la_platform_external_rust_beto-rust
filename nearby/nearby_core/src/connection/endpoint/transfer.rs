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

use crate::connection::endpoint::protocol::ServiceConnection;
use crate::connection::transfer::{IncomingPayloadTracker, OutgoingPayloadTracker};
use crate::{IncomingPayloadType, IncomingTransferState, OutgoingTransferState, PayloadId};
use std::sync::{Arc, Mutex};
use tokio::sync::watch::Receiver;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

/// An implementation of `OutgoingPayloadTracker` that monitors the state of an
/// outgoing payload transfer.
pub(in crate::connection::endpoint) struct OutgoingPayloadTrackerImpl {
    /// A shared reference to the virtual connection, used for cancelling the payload.
    endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
    /// The ID of the payload being tracked.
    payload_id: PayloadId,
    /// A sender for notifying about changes in the payload transfer state.
    state_sender: watch::Sender<OutgoingTransferState>,
    /// The task responsible for monitoring transfer state events.
    state_monitor_task: JoinHandle<()>,
}

impl Drop for OutgoingPayloadTrackerImpl {
    /// Aborts the state monitor task when the tracker is dropped.
    fn drop(&mut self) {
        self.state_monitor_task.abort();
    }
}

impl OutgoingPayloadTracker for OutgoingPayloadTrackerImpl {
    /// Cancels the outgoing payload transfer.
    ///
    /// This attempts to acquire a lock on the virtual connection and calls its
    /// `cancel` method with the payload ID.
    fn cancel(self: Box<Self>) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut endpoint_connection =
            self.endpoint_connection.lock().expect("Outgoing payload tracker lock poisoned");
        if let Some(virtual_connection) = endpoint_connection.as_mut() {
            virtual_connection.cancel(self.payload_id);
        }
    }

    /// Returns a `watch::Receiver` to monitor the state of the transfer.
    fn state(&self) -> Receiver<OutgoingTransferState> {
        self.state_sender.subscribe()
    }
}

impl OutgoingPayloadTrackerImpl {
    /// Creates a new `OutgoingPayloadTrackerImpl`.
    ///
    /// Initializes the tracker with the virtual connection, payload ID, initial
    /// queued state, and a receiver for outgoing transfer events. It also spawns
    /// a task to monitor these events.
    pub(in crate::connection::endpoint) fn new(
        endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
        payload_id: PayloadId,
        queued: bool,
        outgoing_transfer_events: broadcast::Receiver<(PayloadId, OutgoingTransferState)>,
    ) -> Self {
        let init_state = if queued {
            OutgoingTransferState::Queued
        } else {
            OutgoingTransferState::Transferring { bytes_sent: 0 }
        };
        let state_sender = watch::Sender::new(init_state);
        let state_monitor_task = Self::monitor_transfer_state(
            payload_id,
            outgoing_transfer_events,
            state_sender.clone(),
        );

        Self { endpoint_connection, payload_id, state_sender, state_monitor_task }
    }

    /// Spawns a Tokio task to monitor outgoing transfer events for a specific payload.
    ///
    /// This task listens for events from the `outgoing_transfer_events` broadcast channel
    /// and updates the `state_sender` when an event for the tracked payload ID is received.
    fn monitor_transfer_state(
        tracking_payload_id: PayloadId,
        mut outgoing_transfer_events: broadcast::Receiver<(PayloadId, OutgoingTransferState)>,
        state_sender: watch::Sender<OutgoingTransferState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Ok((payload_id, outgoing_receive_state)) =
                outgoing_transfer_events.recv().await
            {
                if payload_id == tracking_payload_id {
                    state_sender.send_modify(|m| *m = outgoing_receive_state);
                }
            }
        })
    }
}

/// An implementation of `IncomingPayloadTracker` that monitors the state of an
/// incoming payload transfer.
pub(in crate::connection::endpoint) struct IncomingPayloadTrackerImpl {
    /// A shared reference to the virtual connection, used for cancelling the payload.
    endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
    /// The ID of the payload being tracked.
    payload_id: PayloadId,
    /// The type of the incoming payload.
    incoming_payload_type: IncomingPayloadType,
    /// A sender for notifying about changes in the payload transfer state.
    state_sender: watch::Sender<IncomingTransferState>,
    /// The task responsible for monitoring transfer state events.
    state_monitor_task: JoinHandle<()>,
}

impl Drop for IncomingPayloadTrackerImpl {
    /// Aborts the state monitor task when the tracker is dropped.
    fn drop(&mut self) {
        self.state_monitor_task.abort();
    }
}

impl IncomingPayloadTracker for IncomingPayloadTrackerImpl {
    /// Cancels the incoming payload transfer.
    ///
    /// This attempts to acquire a lock on the virtual connection and calls its
    /// `cancel` method with the payload ID.
    fn cancel(self: Box<Self>) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut virtual_connection =
            self.endpoint_connection.lock().expect("Incoming payload tracker lock poisoned");
        if let Some(virtual_connection) = virtual_connection.as_mut() {
            virtual_connection.cancel(self.payload_id);
        }
    }

    /// Returns a `watch::Receiver` to monitor the state of the transfer.
    fn state(&self) -> Receiver<IncomingTransferState> {
        self.state_sender.subscribe()
    }

    /// Returns the ID of the payload being transferred.
    fn payload_id(&self) -> PayloadId {
        self.payload_id
    }

    /// Returns the type of the incoming payload.
    fn payload_type(&self) -> &IncomingPayloadType {
        &self.incoming_payload_type
    }
}

impl IncomingPayloadTrackerImpl {
    /// Creates a new `IncomingPayloadTrackerImpl`.
    ///
    /// Initializes the tracker with the virtual connection, payload ID, payload type,
    /// and spawns a task to monitor incoming transfer events.
    pub(in crate::connection::endpoint) fn new(
        endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
        payload_id: PayloadId,
        incoming_transfer_events: broadcast::Receiver<(PayloadId, IncomingTransferState)>,
        incoming_payload_type: IncomingPayloadType,
    ) -> Self {
        let state_sender =
            watch::Sender::new(IncomingTransferState::Transferring { bytes_received: 0 });
        let state_monitor_task = Self::monitor_transfer_state(
            payload_id,
            incoming_transfer_events,
            state_sender.clone(),
        );

        Self {
            endpoint_connection,
            payload_id,
            incoming_payload_type,
            state_sender,
            state_monitor_task,
        }
    }

    /// Spawns a Tokio task to monitor incoming transfer events for a specific payload.
    ///
    /// This task listens for events from the `incoming_transfer_events` broadcast channel
    /// and updates the `state_sender` when an event for the tracked payload ID is received.
    fn monitor_transfer_state(
        tracking_payload_id: PayloadId,
        mut incoming_transfer_events: broadcast::Receiver<(PayloadId, IncomingTransferState)>,
        state_sender: watch::Sender<IncomingTransferState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Ok((payload_id, incoming_transfer_state)) =
                incoming_transfer_events.recv().await
            {
                if payload_id == tracking_payload_id {
                    state_sender.send_modify(|m| *m = incoming_transfer_state);
                }
            }
        })
    }
}
