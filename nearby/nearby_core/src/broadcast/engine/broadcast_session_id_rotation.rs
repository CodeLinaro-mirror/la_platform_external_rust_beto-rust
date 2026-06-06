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

//! Manages the rotation of the broadcast session ID for public advertisements.
//!
//! For identity-based advertisements, the advertisement payload itself changes periodically as new
//! credentials are used, which naturally handles deduplication on the scanner's side. However, for
//! public advertisements, the payload can remain static for long periods.
//!
//! To prevent scanners from incorrectly deduplicating these static public ads from different
//! devices (or from the same device after a restart), we include a "broadcast session ID"—a small, random
//! value in the advertisement. This hint should be rotated periodically (e.g., every 15 minutes)
//! to ensure the advertisement appears "fresh" to scanners.
//!
//! This module provides the `BroadcastSessionIdRotation` struct to track the lifetime of the current
//! hint and determine when it's time to generate a new one.

use crate::broadcast::engine::scheme_encoder::EncodingScheme;
use crate::broadcast::engine::BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS;
use std::time::Duration;
use tokio::time::Instant;

/// Tracks the state for broadcast session ID rotation.
pub(super) struct BroadcastSessionIdRotation {
    /// The timestamp at which the current broadcast session ID was first used for a public advertisement.
    /// This is used to calculate if the 15-minute rotation interval has elapsed.
    /// It is `None` if no public advertisement has been active yet.
    rotation_start_timestamp: Option<Instant>,
    /// Caches whether a public advertisement is currently active.
    has_public_adv: bool,
}

impl BroadcastSessionIdRotation {
    pub(super) fn new() -> Self {
        Self { rotation_start_timestamp: None, has_public_adv: false }
    }

    /// Determines if the broadcast session ID should be rotated based on the current encoding scheme
    /// and the time elapsed.
    ///
    /// A rotation is triggered only at the moment a public advertisement starts broadcasting,
    /// and only if at least 15 minutes have passed since the last rotation. The hint will not
    /// be rotated again while the public advertisement remains active.
    ///
    /// This method also updates the internal state, tracking when a public ad becomes active
    /// for the first time to start the timer.
    pub(super) fn should_rotate(&mut self, encoding_scheme: &EncodingScheme) -> bool {
        let prev_has_public_adv = self.has_public_adv;
        self.has_public_adv =
            encoding_scheme.extended_public.is_some() || encoding_scheme.legacy_public.is_some();
        if !self.has_public_adv || prev_has_public_adv {
            // If no public ad is active, there's no hint to rotate.
            // We also don't rotate while a public ad is already active, only when it transitions
            // from inactive to active.
            return false;
        }

        let current_time_stamp = Instant::now();
        if let Some(rotation_start_timestamp) = self.rotation_start_timestamp {
            // There is a public ad, and we have a previous rotation timestamp.
            // Check if the interval has elapsed.
            if current_time_stamp - rotation_start_timestamp
                >= Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS)
            {
                // Interval elapsed. Reset the timer and signal a rotation.
                self.rotation_start_timestamp = Some(current_time_stamp);
                return true;
            }
            false
        } else {
            // This is the first time a public ad has ever become active. Start the timer.
            // No rotation is needed yet.
            if self.has_public_adv {
                self.rotation_start_timestamp = Some(current_time_stamp);
            }
            false
        }
    }
}
