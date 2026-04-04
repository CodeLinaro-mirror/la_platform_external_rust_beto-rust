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

//! This crate provides a simple HTTP/3 client and server API.
//!
//! # Reserved URI
//!
//! The URI `/up_http3_ctrl_channel` is reserved for internal control messages.
//! Users should not use this URI for their requests.

#[cfg(all(feature = "api_v1", feature = "api_v2"))]
compile_error!("Features 'api_v1' and 'api_v2' cannot be enabled at the same time.");

mod api;
pub use api::*;

#[cfg(feature = "use_quiche_impl")]
mod implementation;
#[cfg(feature = "use_quiche_impl")]
use implementation as backend;

#[cfg(not(feature = "use_quiche_impl"))]
mod stub;
#[cfg(not(feature = "use_quiche_impl"))]
use stub as backend;

pub use backend::{
    new_client, new_client_with_packet_io, new_client_with_socket, new_server,
    new_server_with_packet_io, new_server_with_socket,
};
