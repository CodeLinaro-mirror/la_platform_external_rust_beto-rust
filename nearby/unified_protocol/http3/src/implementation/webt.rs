// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! WebTransport over HTTP/3 (WebTransport V2) Implementation.
//!
//! This module implements the WebTransport over HTTP/3 protocol layer
//! integrated with the custom HTTP/3 implementation.
//!
//! # Specification Version
//! This implementation is based on the **draft-07** version of the
//! WebTransport over HTTP/3 specification:
//! <https://datatracker.ietf.org/doc/html/draft-ietf-webtrans-http3-07>
//!
//! Note that the specification is still evolving (the latest is draft-15 as of mid-2026),
//! and this implementation serves as an alternative/experimental high-performance
//! bounded stack.

pub(crate) mod capsule;
pub(crate) mod constants;
pub(crate) mod pending_prefix;
pub(crate) mod qpack;
pub(crate) mod varint;
