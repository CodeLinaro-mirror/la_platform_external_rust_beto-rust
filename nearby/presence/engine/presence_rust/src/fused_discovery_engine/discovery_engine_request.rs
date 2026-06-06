// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use ble::api::ScanPriority;
use std::cmp::max;
use std::collections::{HashMap, HashSet};

// TODO: add an opaque field to pass through platform-dependent data like WorkSource.
/// Discovery Request to Engine.
#[derive(Default, PartialEq, Clone)]
pub struct DiscoveryEngineRequest {
    pub(crate) priority: Priority,
    pub(crate) discovery_mediums: HashSet<Medium>,
    pub(crate) conditions: HashMap<ActionIdentity, DiscoveryCondition>,
    pub(crate) is_network_connected: bool,
}

impl DiscoveryEngineRequest {
    /// Sets discovery priority.
    pub(crate) fn set_priority(&mut self, priority: Priority) {
        self.priority = priority;
    }

    /// Add medium support for the discovery request.
    pub fn add_medium(&mut self, medium: Medium) -> bool {
        self.discovery_mediums.insert(medium)
    }

    /// Add `condition` for `action` and `identity`.
    pub fn add_condition(
        &mut self,
        action: PresenceAction,
        identity: PresenceIdentity,
        condition: DiscoveryCondition,
    ) {
        let action_identity = ActionIdentity::new(action, identity);
        if let Some(current_condition) = self.conditions.get_mut(&action_identity) {
            current_condition.merge(&condition);
        } else {
            let _ = self.conditions.insert(action_identity, condition);
        }
    }

    /// Return a [`DiscoveryCondition`] given an [`PresenceIdentity`] and a list of
    /// [`PresenceAction`].
    /// The return is the "merged" result from the request's [`self.conditions`], belonging to the
    /// same  [`PresenceIdentity`] together with the [`PresenceAction`]s.
    /// If the request's conditions has a condition keyed by the [`PresenceIdentity`] and
    /// an action of [`PresenceAction::MatchAll`], the condition will be merged into the returned
    /// result as well.
    /// Returns None if no condition matches the [`PresenceIdentity`] and the [`PresenceAction`]s.
    pub(crate) fn get_discovery_condition(
        &self,
        identity: &PresenceIdentity,
        actions: &[PresenceAction],
    ) -> Option<DiscoveryCondition> {
        let mut multiplexed_condition: Option<DiscoveryCondition> = None;
        for action in actions {
            if let Some(condition) =
                self.conditions.get(&ActionIdentity::new(*action, identity.clone()))
            {
                if let Some(condition_to_merge) = multiplexed_condition.as_mut() {
                    condition_to_merge.merge(condition);
                } else {
                    multiplexed_condition = Some((*condition).clone());
                }
            }
        }
        if let Some(match_all_condition) =
            self.conditions.get(&ActionIdentity::new(PresenceAction::MatchAll, identity.clone()))
        {
            if let Some(condition_to_merge) = multiplexed_condition.as_mut() {
                condition_to_merge.merge(match_all_condition);
            } else {
                multiplexed_condition = Some(match_all_condition.clone());
            }
        }
        multiplexed_condition
    }

    pub(crate) fn has_discovery_medium(&self, medium: &Medium) -> bool {
        self.discovery_mediums.contains(medium)
    }
}

/// Requirement of a discovery, including accuracy, zone transition, and motion detection.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiscoveryCondition {
    /// Measurement accuracy.
    pub measurement_accuracy: DistanceMeasurementAccuracy,
    /// Requires zone transition.
    pub is_zone_transition_requested: bool,
    /// Requires device motion.
    pub is_device_motion_requested: bool,
}

impl DiscoveryCondition {
    pub(crate) fn new(
        measurement_accuracy: DistanceMeasurementAccuracy,
        is_zone_transition_requested: bool,
        is_device_motion_requested: bool,
    ) -> Self {
        Self { measurement_accuracy, is_zone_transition_requested, is_device_motion_requested }
    }

    fn merge(&mut self, other: &DiscoveryCondition) {
        // TODO: max of self and other.
        self.measurement_accuracy = max(self.measurement_accuracy, other.measurement_accuracy);
        self.is_zone_transition_requested |= other.is_zone_transition_requested;
        self.is_device_motion_requested |= other.is_device_motion_requested;
    }
}

/// Measurement accuracy for discovery condition.
#[derive(Copy, Clone, Debug, PartialEq, Ord, PartialOrd, Eq, Default)]
pub enum DistanceMeasurementAccuracy {
    /// undefined accuracy.
    Unknown = 0,
    #[default]
    /// Coarse measurement accuracy.
    CoarseAccuracy,
    /// Best available accuracy.
    BestAvailable,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Priority {
    LowLatency,
    Balanced,
    LowPower,
    #[default]
    Passive,
}

impl From<Priority> for ScanPriority {
    fn from(value: Priority) -> Self {
        match value {
            Priority::LowLatency => ScanPriority::LowLatency,
            Priority::Balanced => ScanPriority::Balanced,
            Priority::LowPower => ScanPriority::LowPower,
            Priority::Passive => ScanPriority::Passive,
        }
    }
}

/// Two medium definitions are used by Nearby code base.
/// The `NearbyMedium` is defined in nearby/mediums/NearbyMedium.java.
/// The `Medium` is defined in nearby/connection/Medium.java
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy, Hash)]
pub(crate) enum NearbyMedium {
    // Now only lists elements labeled by @PresenceMedium
    #[default]
    /// Ble medium.
    Ble = 4,
    /// WiFi medium.
    Lan,
}

/// Medium used for discovery.
#[derive(Default, Debug, PartialEq, Eq, Clone, Hash)]
pub enum Medium {
    /// Undefined.
    Unknown = 0,
    /// Bluetooth.
    Bluetooth = 2,
    /// WiFi Hotspot.
    WiFiHotspot,
    #[default]
    /// Ble.
    Ble,
    /// WiFi Lan.
    WiFiLan,
    /// WiFi Aware.
    WiFiAware,
    /// NFC.
    Nfc,
    /// WiFi direct.
    WiFiDirect,
    /// Web Rtc.
    WebRtc,
    /// BLE L2CAP.
    BleL2cap,
    /// USB.
    Usb,
    /// Web RTC without cellular.
    WebRtcNonCellular,
}

impl From<NearbyMedium> for Medium {
    fn from(nearby_medium: NearbyMedium) -> Self {
        match nearby_medium {
            NearbyMedium::Ble => Medium::Ble,
            NearbyMedium::Lan => Medium::WiFiLan,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ActionIdentity {
    action: PresenceAction,
    identity: PresenceIdentity,
}

impl ActionIdentity {
    pub(crate) fn new(action: PresenceAction, identity: PresenceIdentity) -> Self {
        Self { action, identity }
    }
}

/// Represents how an identity should be advertised.
#[derive(Debug, PartialEq, Eq, Hash, Clone)]
#[repr(i32)]
pub enum PresenceIdentity {
    /// `String` field of each variant defines the name of identity provider.
    Unknown(String) = -1,
    /// An advertised identity in which only the user can decode their own advertisements.
    PrivateGroup(String),
    /// An advertised identity in which the user and a group of their trusted contacts can decode an
    /// advertisement.
    ContactsGroup(String),
    /// An advertised identity in which anyone can decode the advertisement.
    ///
    /// Unlike other identity types which involve advertisement encryption and connection
    /// authentication. Public Identity based advertising and discovery are designed to facilitate
    /// presence sensing between devices that are unknown to each other. Clients are encouraged to
    /// be aware that:
    ///   * The public identity advertising is not encrypted.
    ///   * A discovered device is not authenticated and may be malicious.
    ///   * Nearby Connections API exposes an authentication token when a data transport connection
    ///     is established by Nearby Connections. It is recommended that clients implement their own
    ///     authentication mechanism based on the authentication token.
    Public(String),
}

impl Default for PresenceIdentity {
    fn default() -> Self {
        PresenceIdentity::Public(String::new())
    }
}

/// [`PresenceAction`] defines an Action of Presence Spec and is used to define a discovery request.
/// Action is one of the criteria to match a request with an advertisement. Action matches when
/// their action identifier are equal to each other.
/// A [`Self::MatchAll`] action matches any other actions.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PresenceAction {
    /// include an action identifier.
    Action(u32),
    /// match to any actions.
    MatchAll,
}
