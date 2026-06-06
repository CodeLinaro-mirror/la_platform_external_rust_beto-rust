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

load("//devtools/deps/check:deps_check.bzl", "check_dependencies")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//visibility:public"],
)

config_setting(
    name = "tidepool_enabled",
    flag_values = {"//third_party/beto_core/nearby:enable_tidepool": "True"},
)

config_setting(
    name = "encrypted_identity_enabled",
    flag_values = {"//third_party/beto_core/nearby:enable_encrypted_identity": "True"},
)

_COMMON_DEPS = [
    # go/keep-sorted start
    "//third_party/beto_core/common/device_info",
    "//third_party/beto_core/common/storage",
    "//third_party/beto_core/nearby/common",
    "//third_party/beto_core/nearby/crypto/crypto_provider",
    "//third_party/beto_core/nearby/identity/credential_proto",
    "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
    "//third_party/beto_core/nearby/unified_protocol/up_adv",
    "//third_party/protobuf/rust:protobuf",
    "//third_party/rust/arc_swap/v1:arc_swap",
    "//third_party/rust/base64/v0_22:base64",
    "//third_party/rust/chrono/v0_4:chrono",
    "//third_party/rust/futures/v0_3:futures",
    "//third_party/rust/log/v0_4:log",
    "//third_party/rust/rand/v0_9:rand",
    "//third_party/rust/serde/v1:serde",
    "//third_party/rust/serde_json/v1:serde_json",
    "//third_party/rust/thiserror/v2:thiserror",
    "//third_party/rust/tokio/v1:tokio",
    "//third_party/rust/uuid/v1:uuid",
    # go/keep-sorted end
]

rust_library(
    name = "identity_codec",
    srcs = glob(["src/**/*.rs"]),
    aliases = {
        "//third_party/beto_core/nearby/unified_protocol/up_adv": "up_adv",
    },
    crate_features = [
        "raw_private_key_permit",
        "std",
    ] + select({
        ":tidepool_enabled": ["tidepool"],
        "//conditions:default": [],
    }) + select({
        ":encrypted_identity_enabled": ["encrypted_identity"],
        "//conditions:default": [],
    }),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
        "//third_party/rust/serde_derive/v1:serde_derive",
    ],
    deps = _COMMON_DEPS + [
        "//third_party/beto_core/nearby/identity/identity_manager",
        "//third_party/beto_core/nearby/presence/ldt_np_adv",
    ],
)

rust_library(
    name = "identity_codec_test_utils",
    testonly = True,
    srcs = glob(["src/**/*.rs"]),
    aliases = {
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils": "identity_manager",
    },
    crate_features = [
        "raw_private_key_permit",
        "std",
        "test-utils",
        "test-fake",
        # "api_v1",
    ] + select({
        ":tidepool_enabled": ["tidepool"],
        "//conditions:default": [],
    }) + select({
        ":encrypted_identity_enabled": ["encrypted_identity"],
        "//conditions:default": [],
    }),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
        "//third_party/rust/serde_derive/v1:serde_derive",
    ],
    deps = _COMMON_DEPS + [
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils",
        "//third_party/beto_core/nearby/identity/identity_provider",
        "//third_party/beto_core/nearby/identity/keystore",
        "//third_party/rust/hex_literal/v0_4:hex_literal",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/proptest/v1:proptest",
        "//third_party/rust/rstest/v0_17:rstest",
        "//third_party/rust/serial_test/v3:serial_test",
        "//third_party/rust/tempfile/v3:tempfile",
    ],
)

rust_test(
    name = "identity_codec_test",
    crate = ":identity_codec_test_utils",
    deps = [],
)

build_test(
    name = "identity_codec_build_test",
    targets = [
        ":identity_codec",
    ],
)

check_dependencies(
    name = "identity_codec_dependencies_test",
    of = [":identity_codec"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
