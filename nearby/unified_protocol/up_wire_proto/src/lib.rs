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

//! protobuf used by UP wire transfer.

/// Rust representation of the UP proto.
#[allow(
    missing_docs,
    unused_results,
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::useless_conversion,
    clippy::manual_range_patterns,
    clippy::uninlined_format_args,
    clippy::derivable_impls,
    clippy::unnecessary_cast,
    clippy::clone_on_copy,
    clippy::unnecessary_fallible_conversions,
    clippy::needless_borrow
)]
#[cfg(not(any(feature = "blaze", feature = "soong")))]
pub mod proto {
    #[allow(nonstandard_style, missing_docs, unused_imports, clippy::all)]
    pub mod control_frame_v2 {
        include!(concat!(env!("OUT_DIR"), "/protobuf_generated/control_frame.u.pb.rs"));
    }

    pub use control_frame_v2::*;

    /// Version 0.3 of the control frame proto.
    pub mod v0_3 {
        #[allow(nonstandard_style, missing_docs, unused_imports, clippy::all)]
        pub mod control_frame_v3 {
            include!(concat!(env!("OUT_DIR"), "/protobuf_generated/control_frame_v0_3.u.pb.rs"));
        }

        pub use control_frame_v3::*;
    }
}

#[cfg(any(feature = "blaze", feature = "soong"))]
pub mod proto {
    pub use up_wire_rust_proto::*;

    /// Version 0.3 of the control frame proto.
    pub mod v0_3 {
        pub use up_wire_v0_3_rust_proto::*;
    }
}
