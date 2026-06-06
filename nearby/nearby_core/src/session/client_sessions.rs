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

#![allow(dead_code)]
#![allow(unused_variables)]

#[cfg(not(any(feature = "blaze", feature = "soong")))]
use crate::api::{CoapRequest, CoapResponse};
use crate::api::{
    DeviceToDeviceError, HighBandwidthClientSession, HttpRequest, HttpResponse,
    OptimizationProfile, Session, SmallMessageClientSession, WebTransportSession,
};
use crate::session::transport::client_transport::PeerTransportClientImpl as PeerTransportClient;
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(crate) struct SmallMessageClientSessionImpl {
    pub(crate) peer_transport_client: Arc<Mutex<PeerTransportClient>>,
}

impl Session for SmallMessageClientSessionImpl {}

#[async_trait]
impl SmallMessageClientSession for SmallMessageClientSessionImpl {
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_request(
        &self,
        _request: CoapRequest,
    ) -> Result<CoapResponse, DeviceToDeviceError> {
        todo!()
    }

    async fn split_high_bandwidth_session(
        &self,
        _optimization_profile: OptimizationProfile,
    ) -> Result<Box<dyn HighBandwidthClientSession>, DeviceToDeviceError> {
        todo!()
    }

    async fn close(self: Box<Self>) {
        let _client = self.peer_transport_client.lock().await;
        // Depending on whether close consumes `self`, we might need to handle this differently.
        // Assuming close is `&mut self` or we extract it.
        // Actually `PeerTransportClient::close` takes `self` in our previous signature:
        // `pub(crate) async fn close(self) { todo!() }`
        // We can't call a method that takes `self` on a value behind a Mutex without taking it out.
        // For now, let's just leave it as todo!().
        todo!()
    }
}

pub(crate) struct HighBandwidthClientSessionImpl {
    pub(crate) peer_transport_client: Arc<Mutex<PeerTransportClient>>,
}

impl Session for HighBandwidthClientSessionImpl {}

#[async_trait]
impl SmallMessageClientSession for HighBandwidthClientSessionImpl {
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_request(
        &self,
        _request: CoapRequest,
    ) -> Result<CoapResponse, DeviceToDeviceError> {
        todo!()
    }

    async fn split_high_bandwidth_session(
        &self,
        _optimization_profile: OptimizationProfile,
    ) -> Result<Box<dyn HighBandwidthClientSession>, DeviceToDeviceError> {
        todo!()
    }

    async fn close(self: Box<Self>) {
        todo!()
    }
}

#[async_trait]
impl HighBandwidthClientSession for HighBandwidthClientSessionImpl {
    async fn send_request(
        &self,
        _request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError> {
        todo!()
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        todo!()
    }

    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn split_small_message_session(
        &self,
    ) -> Result<Box<dyn SmallMessageClientSession>, DeviceToDeviceError> {
        todo!()
    }
}
