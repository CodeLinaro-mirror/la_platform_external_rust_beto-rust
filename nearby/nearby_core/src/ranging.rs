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

//! This module defines the traits for ranging, which is the process of measuring
//! the proximity to a nearby device.

pub(crate) mod manager;

use crate::discovery::DeviceUniqueId;
use crate::medium::Rssi;
use crate::{ProximityInfo, RangingAccuracyRequirement};
use async_trait::async_trait;
#[cfg(test)]
use mockall::automock;
use tokio::sync::{mpsc, watch};

/// Manages ranging sessions with nearby devices.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait RangingManager: Send + Sync {
    /// Creates a new handle to manage ranging for a specific device.
    ///
    /// # Arguments
    /// * `device_unique_id` - The unique ID of the device to range with.
    /// * `ranging_accuracy_requirement` - The desired accuracy for ranging.
    /// * `coarse_ranging_source` - An optional source of coarse ranging data, like RSSI.
    fn new_handle(
        &self,
        device_unique_id: DeviceUniqueId,
        ranging_accuracy_requirement: RangingAccuracyRequirement,
        coarse_ranging_source: Option<mpsc::Receiver<Rssi>>,
    ) -> Box<dyn RangingHandle>;
}

/// A handle to a specific ranging session.
#[async_trait]
pub trait RangingHandle: Send + Sync {
    /// Provides a watch receiver for the latest proximity information to a nearby device.
    ///
    /// If the emitted value is `None`, it indicates that no recent or valid ranging data
    /// is currently available for the monitored device.
    fn proximity(&self) -> watch::Receiver<Option<ProximityInfo>>;

    /// Updates the desired accuracy for the ranging session.
    fn update_accuracy(&self, ranging_accuracy_requirement: RangingAccuracyRequirement);
}
