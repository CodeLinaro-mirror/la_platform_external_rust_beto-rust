// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! This crate provides CoAP RFC8323 and RFC7252 implementations for Unified Protocol

mod api;
pub use api::{
    AuthMode, CoapClient, CoapClientEvent, CoapCode, CoapRequest, CoapRequestHandler, CoapResponse,
    CoapResponseCode, CoapServer, CoapServerEvent, PeerConnection, PeerConnectionEvent,
    UpCoapError,
};

mod transport;
pub use transport::{L2capPacketIoTransport, StreamTransport, Transport, UdpTransport};

mod server;
pub use server::new_server;

mod client;
pub use client::new_client;

mod rfc8323;

mod common;

mod transport_adapter;

mod tls;

#[cfg(feature = "blaze")]
mod bssl_tls_tokio;
