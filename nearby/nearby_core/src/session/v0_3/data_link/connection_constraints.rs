// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::OptimizationProfile;

/// Constraints provided by the client to guide bandwidth management decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionConstraints {
    /// Request a low-bandwidth, power-efficient medium (e.g., BLE).
    LowBandwidth,
    /// Request a high-bandwidth medium (e.g., Wi-Fi Direct or LAN).
    HighBandwidth {
        /// The profile to use for optimizing the connection (e.g., throughput vs. latency).
        optimization_profile: OptimizationProfile,
        /// Whether the client expects to maintain multiple concurrent sessions over this link.
        expect_concurrent_sessions: bool,
    },
}

impl ConnectionConstraints {
    /// Returns true if the constraints require bulk transfer.
    pub(super) fn is_bulk_transfer(&self) -> bool {
        matches!(
            self,
            Self::HighBandwidth { optimization_profile: OptimizationProfile::BulkTransfer, .. }
        )
    }

    pub(super) fn expect_concurrent_sessions(&self) -> bool {
        match self {
            Self::HighBandwidth { expect_concurrent_sessions, .. } => *expect_concurrent_sessions,
            _ => false,
        }
    }

    /// Aggregates multiple connection constraints into a single required constraint.
    #[allow(dead_code)]
    pub(crate) fn aggregate<'a, I>(constraints: I) -> Option<Self>
    where
        I: IntoIterator<Item = &'a ConnectionConstraints>,
    {
        constraints
            .into_iter()
            .cloned() // Convert references to owned values for easier reduction
            .reduce(|acc, next| match (acc, next) {
                // If both are HighBandwidth, merge their internal constraints
                (
                    ConnectionConstraints::HighBandwidth {
                        optimization_profile: p1,
                        expect_concurrent_sessions: c1,
                    },
                    ConnectionConstraints::HighBandwidth {
                        optimization_profile: p2,
                        expect_concurrent_sessions: c2,
                    },
                ) => {
                    // BulkTransfer wins over AudioVideoStreaming
                    let optimization_profile = match (p1, p2) {
                        (OptimizationProfile::BulkTransfer, _)
                        | (_, OptimizationProfile::BulkTransfer) => {
                            OptimizationProfile::BulkTransfer
                        }
                        _ => OptimizationProfile::AudioVideoStreaming,
                    };

                    ConnectionConstraints::HighBandwidth {
                        optimization_profile,
                        expect_concurrent_sessions: c1 || c2,
                    }
                }
                // If either one is HighBandwidth, it overrides LowBandwidth entirely
                (
                    high @ ConnectionConstraints::HighBandwidth { .. },
                    ConnectionConstraints::LowBandwidth,
                ) => high,
                (
                    ConnectionConstraints::LowBandwidth,
                    high @ ConnectionConstraints::HighBandwidth { .. },
                ) => high,
                // If both are LowBandwidth, it remains LowBandwidth
                (ConnectionConstraints::LowBandwidth, ConnectionConstraints::LowBandwidth) => {
                    ConnectionConstraints::LowBandwidth
                }
            })
    }
}
