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
//
//

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::device_connection::incoming::{
    IncomingDeviceLink, IncomingDeviceLinkState,
};
use crate::connection::endpoint::device_connection::outgoing::{
    OutgoingDeviceLink, OutgoingDeviceLinkState,
};
use crate::connection::endpoint::protocol::SignalingChannel;
use crate::connection::ConnectionError;
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager};
use crate::ConnectionConstraints;
use async_trait::async_trait;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{watch, Mutex as AsyncMutex};

static OUTGOING_DEVICE_LINK_CONTEXT: LazyLock<FakeOutgoingDeviceLinkContext> =
    LazyLock::new(FakeOutgoingDeviceLinkContext::new);

struct FakeOutgoingDeviceLinkContext {
    inner: Arc<Mutex<FakeOutgoingDeviceLinkInner>>,
    state_sender: watch::Sender<OutgoingDeviceLinkState>,
    state_receiver: watch::Receiver<OutgoingDeviceLinkState>,
}

impl FakeOutgoingDeviceLinkContext {
    fn new() -> Self {
        let (tx, rx) = watch::channel(OutgoingDeviceLinkState::default());
        Self {
            inner: Arc::new(Mutex::new(FakeOutgoingDeviceLinkInner {
                last_func_calls: vec![],
                update_constraints_results: vec![],
            })),
            state_sender: tx,
            state_receiver: rx,
        }
    }
}

struct FakeOutgoingDeviceLinkInner {
    last_func_calls: Vec<OutgoingDeviceLinkFuncCall>,
    update_constraints_results: Vec<Result<(), ConnectionError>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OutgoingDeviceLinkFuncCall {
    New,
    UpdateConstraints(ConnectionConstraints),
    BindSignalingChannel,
    NotifyMediumFailed,
    UpdateConnectionInfo(Vec<ConnectionInfo>),
    Disconnect,
}

#[derive(Clone)]
pub(crate) struct FakeOutgoingDeviceLink {
    inner: Arc<Mutex<FakeOutgoingDeviceLinkInner>>,
    state_receiver: watch::Receiver<OutgoingDeviceLinkState>,
}

impl FakeOutgoingDeviceLink {
    pub(crate) fn reset() {
        let mut inner = OUTGOING_DEVICE_LINK_CONTEXT.inner.lock().unwrap();
        inner.last_func_calls.clear();
        inner.update_constraints_results.clear();
        let _ = OUTGOING_DEVICE_LINK_CONTEXT.state_sender.send(OutgoingDeviceLinkState::default());
    }

    pub(crate) fn last_func_call() -> Option<OutgoingDeviceLinkFuncCall> {
        OUTGOING_DEVICE_LINK_CONTEXT.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_state(state: OutgoingDeviceLinkState) {
        let _ = OUTGOING_DEVICE_LINK_CONTEXT.state_sender.send(state);
    }

    pub(crate) fn set_update_constraints_result(result: Result<(), ConnectionError>) {
        OUTGOING_DEVICE_LINK_CONTEXT.inner.lock().unwrap().update_constraints_results.push(result);
    }
}

#[async_trait]
impl OutgoingDeviceLink for FakeOutgoingDeviceLink {
    fn new(
        _medium_manager: Arc<dyn MediumManager>,
        _adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        _migration_lock: Arc<AsyncMutex<()>>,
        _connection_info_list: Vec<ConnectionInfo>,
    ) -> Self {
        OUTGOING_DEVICE_LINK_CONTEXT
            .inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(OutgoingDeviceLinkFuncCall::New);
        Self {
            inner: OUTGOING_DEVICE_LINK_CONTEXT.inner.clone(),
            state_receiver: OUTGOING_DEVICE_LINK_CONTEXT.state_receiver.clone(),
        }
    }

    async fn update_constraints(
        &mut self,
        constraints: ConnectionConstraints,
    ) -> Result<(), ConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(OutgoingDeviceLinkFuncCall::UpdateConstraints(constraints));
        let result = inner
            .update_constraints_results
            .pop()
            .expect("FakeOutgoingDeviceLink::update_constraints called but no result configured");
        if result.is_ok() {
            let current_state = OUTGOING_DEVICE_LINK_CONTEXT.state_receiver.borrow().clone();
            if current_state == OutgoingDeviceLinkState::None {
                let _ = OUTGOING_DEVICE_LINK_CONTEXT
                    .state_sender
                    .send(OutgoingDeviceLinkState::Connecting);
            }
        }
        result
    }

    async fn bind_signaling_channel(
        &mut self,
        _signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    ) {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(OutgoingDeviceLinkFuncCall::BindSignalingChannel);
    }

    async fn notify_medium_failed(&mut self) {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(OutgoingDeviceLinkFuncCall::NotifyMediumFailed);
    }

    async fn update_connection_info(&mut self, connection_info_list: Vec<ConnectionInfo>) {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(OutgoingDeviceLinkFuncCall::UpdateConnectionInfo(connection_info_list));
    }

    fn state_receiver(&self) -> watch::Receiver<OutgoingDeviceLinkState> {
        self.state_receiver.clone()
    }

    async fn disconnect(&mut self) {
        self.inner.lock().unwrap().last_func_calls.push(OutgoingDeviceLinkFuncCall::Disconnect);
    }
}

static INCOMING_DEVICE_LINK_CONTEXT: LazyLock<FakeIncomingDeviceLinkContext> =
    LazyLock::new(FakeIncomingDeviceLinkContext::new);

struct FakeIncomingDeviceLinkContext {
    inner: Arc<Mutex<FakeIncomingDeviceLinkInner>>,
    state_sender: watch::Sender<IncomingDeviceLinkState>,
    state_receiver: watch::Receiver<IncomingDeviceLinkState>,
}

impl FakeIncomingDeviceLinkContext {
    fn new() -> Self {
        let (tx, rx) = watch::channel(IncomingDeviceLinkState::default());
        Self {
            inner: Arc::new(Mutex::new(FakeIncomingDeviceLinkInner { last_func_calls: vec![] })),
            state_sender: tx,
            state_receiver: rx,
        }
    }
}

struct FakeIncomingDeviceLinkInner {
    last_func_calls: Vec<IncomingDeviceLinkFuncCall>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum IncomingDeviceLinkFuncCall {
    New,
    BindSignalingChannel,
    Disconnect,
}

#[derive(Clone)]
pub(crate) struct FakeIncomingDeviceLink {
    inner: Arc<Mutex<FakeIncomingDeviceLinkInner>>,
    state_receiver: watch::Receiver<IncomingDeviceLinkState>,
}

impl FakeIncomingDeviceLink {
    pub(crate) fn reset() {
        let mut inner = INCOMING_DEVICE_LINK_CONTEXT.inner.lock().unwrap();
        inner.last_func_calls.clear();
        let _ = INCOMING_DEVICE_LINK_CONTEXT.state_sender.send(IncomingDeviceLinkState::default());
    }

    pub(crate) fn last_func_call() -> Option<IncomingDeviceLinkFuncCall> {
        INCOMING_DEVICE_LINK_CONTEXT.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_state(state: IncomingDeviceLinkState) {
        let _ = INCOMING_DEVICE_LINK_CONTEXT.state_sender.send(state);
    }
}

#[async_trait]
impl IncomingDeviceLink for FakeIncomingDeviceLink {
    fn new(
        _medium_manager: Arc<dyn MediumManager>,
        _adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        _migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self {
        INCOMING_DEVICE_LINK_CONTEXT
            .inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(IncomingDeviceLinkFuncCall::New);
        Self {
            inner: INCOMING_DEVICE_LINK_CONTEXT.inner.clone(),
            state_receiver: INCOMING_DEVICE_LINK_CONTEXT.state_receiver.clone(),
        }
    }

    async fn bind_signaling_channel(
        &mut self,
        _connection_medium: ConnectionMedium,
        _signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    ) {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(IncomingDeviceLinkFuncCall::BindSignalingChannel);
    }

    fn state_receiver(&self) -> watch::Receiver<IncomingDeviceLinkState> {
        self.state_receiver.clone()
    }

    async fn disconnect(&mut self) {
        self.inner.lock().unwrap().last_func_calls.push(IncomingDeviceLinkFuncCall::Disconnect);
    }
}
