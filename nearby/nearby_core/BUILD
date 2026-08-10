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
load("//devtools/rust/build_defs:rules.bzl", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

config_setting(
    name = "v0_3_enabled",
    flag_values = {"//third_party/beto_core/nearby:enable_v0_3": "true"},
)

_COMMON_DEPS = [
    # Local workspace dependencies
    # go/keep-sorted start
    "//third_party/beto_core/nearby/common",
    "//third_party/beto_core/nearby/connections/connections_adv/connections_adv",
    "//third_party/beto_core/nearby/connections/connections_adv/mediums_adv",
    "//third_party/beto_core/nearby/connections/nc_multiplex_proto:nc_multiplex_proto",
    "//third_party/beto_core/nearby/connections/nc_wire_proto:nc_wire_proto",
    "//third_party/beto_core/nearby/crypto/crypto_provider",
    "//third_party/beto_core/nearby/crypto/crypto_provider_default",
    "//third_party/beto_core/nearby/identity/keystore",
    "//third_party/beto_core/nearby/medium/ble",
    "//third_party/beto_core/nearby/medium/mdns",
    "//third_party/beto_core/nearby/medium/nfc:nearby_nfc",
    "//third_party/beto_core/nearby/medium/wifi_aware",
    "//third_party/beto_core/nearby/medium/wifi_direct",
    "//third_party/beto_core/nearby/medium/wifi_utilities",
    "//third_party/beto_core/nearby/nearby_core/src/analytics/proto:core_analytics_proto",
    "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
    "//third_party/beto_core/nearby/unified_protocol/http3",
    "//third_party/beto_core/nearby/unified_protocol/http:http_lib",
    "//third_party/beto_core/nearby/unified_protocol/up_adv",
    "//third_party/beto_core/nearby/unified_protocol/up_wire_proto",
    # go/keep-sorted end

    # Crates.io dependencies
    # go/keep-sorted start
    "//third_party/protobuf/rust:protobuf",
    "//third_party/rust/anyhow/v1:anyhow",
    "//third_party/rust/base64/v0_22:base64",
    "//third_party/rust/bitflags/v2:bitflags",
    "//third_party/rust/chrono/v0_4:chrono",
    "//third_party/rust/futures/v0_3:futures",
    "//third_party/rust/hex/v0_4:hex",
    "//third_party/rust/log/v0_4:log",
    "//third_party/rust/nom/v8:nom",
    "//third_party/rust/num_enum/v0_7:num_enum",
    "//third_party/rust/rand/v0_8:rand",
    "//third_party/rust/serde_json/v1:serde_json",
    "//third_party/rust/tempfile/v3:tempfile",
    "//third_party/rust/thiserror/v2:thiserror",
    "//third_party/rust/tokio/v1:tokio",
    "//third_party/rust/tokio_util/v0_7:tokio_util",
    "//third_party/rust/uuid/v1:uuid",
    # go/keep-sorted end
]

_REPLACED_DEP_MAP = {
    "//third_party/beto_core/nearby/medium/ble": "//third_party/beto_core/nearby/medium/ble:ble_test",
    "//third_party/beto_core/nearby/medium/mdns": "//third_party/beto_core/nearby/medium/mdns:mdns_test",
    "//third_party/beto_core/nearby/medium/wifi_aware": "//third_party/beto_core/nearby/medium/wifi_aware:wifi_aware_test_utils",
    "//third_party/beto_core/nearby/medium/wifi_direct": "//third_party/beto_core/nearby/medium/wifi_direct:wifi_direct_test_utils",
    "//third_party/beto_core/nearby/medium/wifi_utilities": "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils",
}

_TESTING_COMMON_DEPS = [
    _REPLACED_DEP_MAP.get(d, d)
    for d in _COMMON_DEPS
]

rust_library(
    name = "nearby_core",
    srcs = glob(["src/**/*.rs"]),
    crate_features = [
        "std",
        "blaze",
    ] + select({
        ":v0_3_enabled": ["v0_3"],
        "//conditions:default": [],
    }),
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = _COMMON_DEPS + [
        "//third_party/beto_core/common/storage",
        "//third_party/beto_core/nearby/identity/identity_codec",
        "//third_party/beto_core/nearby/identity/identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider",
    ],
)

rust_library(
    name = "nearby_core_testing",
    testonly = True,
    srcs = glob(["src/**/*.rs"]),
    aliases = {
        "//third_party/beto_core/common/storage:storage_test_fake": "storage",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils": "identity_codec",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils": "identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils": "identity_provider",
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
        "//third_party/beto_core/nearby/medium/mdns:mdns_test": "mdns",
        "//third_party/beto_core/nearby/medium/wifi_aware:wifi_aware_test_utils": "wifi_aware",
        "//third_party/beto_core/nearby/medium/wifi_direct:wifi_direct_test_utils": "wifi_direct",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils": "wifi_utilities",
    },
    crate_features = [
        "std",
        "blaze",
        "test-utils",
    ] + select({
        ":v0_3_enabled": ["v0_3"],
        "//conditions:default": [],
    }),
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    rustc_flags = select({
        "//tools/compilation_mode:opt": [
            "-Copt-level=z",
            "-Cdebuginfo=0",
            "-Ccodegen-units=1",
            "-Cstrip=symbols",
        ],
        "//conditions:default": [],
    }),
    deps = _TESTING_COMMON_DEPS + [
        "//third_party/beto_core/common/storage:storage_test_fake",
        "//third_party/beto_core/nearby/crypto/crypto_provider_rustcrypto",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils",
        "//third_party/rust/mockall/v0_13:mockall",
    ],
)

rust_test(
    name = "nearby_core_test",
    srcs = glob(
        ["src/**/*.rs"],
        exclude = [
            "src/analytics/tests/mock_clearcut_uploader.rs",
            "src/analytics/tests/clearcut_telemetry_client_tests.rs",
        ],
    ),
    aliases = {
        "//third_party/beto_core/common/storage:storage_test_fake": "storage",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils": "identity_codec",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils": "identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils": "identity_provider",
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
        "//third_party/beto_core/nearby/medium/mdns:mdns_test": "mdns",
        "//third_party/beto_core/nearby/medium/wifi_aware:wifi_aware_test_utils": "wifi_aware",
        "//third_party/beto_core/nearby/medium/wifi_direct:wifi_direct_test_utils": "wifi_direct",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils": "wifi_utilities",
    },
    crate_features = [
        "std",
        "blaze",
        "test-utils",
    ] + select({
        ":v0_3_enabled": ["v0_3"],
        "//conditions:default": [],
    }),
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = _TESTING_COMMON_DEPS + [
        "//third_party/beto_core/common/storage:storage_test_fake",
        "//third_party/beto_core/nearby/crypto/crypto_provider_rustcrypto",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/serial_test/v3:serial_test",
    ],
)

rust_test(
    name = "integration_test",
    timeout = "short",
    srcs = glob(
        ["tests/**/*.rs"],
        exclude = [
            "tests/**/*.orig",
            "tests/**/._*",
        ],
    ),
    aliases = {
        ":nearby_core_testing": "nearby_core",
        "//third_party/beto_core/common/storage:storage_test_fake": "storage",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils": "identity_codec",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils": "identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils": "identity_provider",
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils": "wifi_utilities",
    },
    args = ["--test-threads=1"],
    crate_features = [
        "std",
        "blaze",
        "test-utils",
    ] + select({
        ":v0_3_enabled": ["v0_3"],
        "//conditions:default": [],
    }),
    crate_root = "tests/integration_tests.rs",
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    rustc_flags = select({
        "//tools/compilation_mode:opt": [
            "-Copt-level=z",
            "-Cdebuginfo=0",
            "-Ccodegen-units=1",
            "-Cstrip=symbols",
        ],
        "//conditions:default": [],
    }),
    deps = [
        ":nearby_core_testing",
        "//third_party/beto_core/common/storage:storage_test_fake",
        "//third_party/beto_core/nearby/common",
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/beto_core/nearby/crypto/crypto_provider_rustcrypto",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils",
        "//third_party/beto_core/nearby/medium/ble:ble_test",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils",
        "//third_party/beto_core/nearby/nearby_core/src/analytics/proto:core_analytics_proto",
        "//third_party/beto_core/nearby/nearby_core/test_utils:nearby_core_test_utils",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/anyhow/v1:anyhow",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/serial_test/v3:serial_test",
        "//third_party/rust/tempfile/v3:tempfile",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
        "//third_party/rust/uuid/v1:uuid",
    ],
)

check_dependencies(
    name = "nearby_core_dependencies_test",
    of = [":nearby_core"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv|base|util|strings|net|security|concurrent|i18n|prodkernel|stats|testing|devtools|turquoise|borg)",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
