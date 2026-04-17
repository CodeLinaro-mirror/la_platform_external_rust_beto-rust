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

//! This module defines traits for tracking the state of ongoing payload transfers.

use crate::{IncomingPayloadType, IncomingTransferState, OutgoingTransferState, PayloadId};
use tokio::sync::watch;

/// A trait for tracking the state of an outgoing payload.
#[allow(unused)]
pub(crate) trait OutgoingPayloadTracker: Send + Sync {
    /// Cancels the outgoing payload transfer.
    ///
    /// This method consumes `self` to ensure that the tracker is used for a
    /// single cancellation operation.
    fn cancel(self: Box<Self>);
    /// Returns a `watch::Receiver` to monitor the state of the transfer.
    fn state(&self) -> watch::Receiver<OutgoingTransferState>;
}

/// A trait for tracking the state of an incoming payload.
#[allow(unused)]
pub(crate) trait IncomingPayloadTracker: Send + Sync {
    /// Cancels the incoming payload transfer.
    ///
    /// This method consumes `self` to ensure that the tracker is used for a
    /// single cancellation operation.
    fn cancel(self: Box<Self>);
    /// Returns a `watch::Receiver` to monitor the state of the transfer.
    fn state(&self) -> watch::Receiver<IncomingTransferState>;
    /// The ID of the payload being transferred.
    fn payload_id(&self) -> PayloadId;
    /// The type of the incoming payload.
    fn payload_type(&self) -> &IncomingPayloadType;
}
