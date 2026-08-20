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

use crate::session::v0_3::data_link::ConnectionConstraints;
use crate::OptimizationProfile;

#[test]
fn test_aggregate_empty() {
    let constraints: [&ConnectionConstraints; 0] = [];
    assert_eq!(ConnectionConstraints::aggregate(constraints), None);
}

#[test]
fn test_aggregate_all_low_bandwidth() {
    let constraints = [ConnectionConstraints::LowBandwidth, ConnectionConstraints::LowBandwidth];
    assert_eq!(
        ConnectionConstraints::aggregate(&constraints),
        Some(ConnectionConstraints::LowBandwidth)
    );
}

#[test]
fn test_aggregate_high_bandwidth() {
    let constraints = [
        ConnectionConstraints::LowBandwidth,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: true,
        },
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
    ];
    assert_eq!(
        ConnectionConstraints::aggregate(&constraints),
        Some(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: true,
        })
    );
}
