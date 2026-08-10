# Copyright 2025 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#      http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_shared_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

# We define the shared library in this subdirectory so it can be named "betocore"
# without conflicting with the main "betocore" rust_library target.
# This fixes the UniFFI namespace mismatch error in google3.
rust_shared_library(
    name = "betocore",
    srcs = ["//third_party/beto_core/nearby/nearby_core_ffi:rust_sources"],
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = select({
        "//third_party/beto_core/nearby/nearby_core_ffi:v0_3_enabled": ["v0_3"],
        "//conditions:default": [],
    }),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    rustc_flags = select({
        "//tools/compilation_mode:opt": [
            "-Copt-level=z",
            "-Cdebuginfo=0",
            "-Ccodegen-units=1",
            "-Cstrip=symbols",
            "-Cpanic=abort",
        ],
        "//conditions:default": [],
    }),
    deps = [
        "//third_party/beto_core/common/storage",
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/identity/identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider",
        "//third_party/beto_core/nearby/identity/keystore",
        "//third_party/beto_core/nearby/medium/nfc:nearby_nfc",
        "//third_party/beto_core/nearby/medium/wifi_utilities",
        "//third_party/beto_core/nearby/nearby_core",
        "//third_party/beto_core/nearby/nearby_core/src/analytics/proto:core_analytics_proto",
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/shm_ringbuffer",
        "//third_party/protobuf/rust:protobuf",
        "//third_party/rust/anyhow/v1:anyhow",
        "//third_party/rust/libc/v0_2:libc",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
        "//third_party/rust/url/v2:url",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/mdns",
            "//third_party/beto_core/nearby/medium/wifi_aware",
            "//third_party/beto_core/nearby/medium/wifi_direct",
            "//third_party/rust/android_logger/v0_13:android_logger",
            "//third_party/rust/jni/v0_21:jni",
        ],
        "//third_party/bazel_platforms/os:ios": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/mdns",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/mdns",
        ],
        "//conditions:default": [],
    }),
    alwayslink = 1,
)
