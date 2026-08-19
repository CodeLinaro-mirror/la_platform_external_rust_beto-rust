# Copyright 2026 Google LLC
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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "nearby_core_test_utils",
    testonly = True,
    srcs = glob(["src/**/*.rs"]),
    aliases = {
        "//third_party/beto_core/common/storage:storage_test_fake": "storage",
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
        "//third_party/beto_core/nearby/medium/wifi_direct:wifi_direct_test_utils": "wifi_direct",
        "//third_party/beto_core/nearby/medium/wifi_aware:wifi_aware_test_utils": "wifi_aware",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils": "wifi_utilities",
        "//third_party/beto_core/nearby/medium/mdns:mdns_test": "mdns",
        "//third_party/beto_core/nearby/nearby_core:nearby_core_testing": "nearby_core",
    },
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/common/storage:storage_test_fake",
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/beto_core/nearby/identity/keystore",
        "//third_party/beto_core/nearby/medium/ble:ble_test",
        "//third_party/beto_core/nearby/medium/mdns:mdns_test",
        "//third_party/beto_core/nearby/medium/nfc:nearby_nfc",
        "//third_party/beto_core/nearby/medium/wifi_aware:wifi_aware_test_utils",
        "//third_party/beto_core/nearby/medium/wifi_direct:wifi_direct_test_utils",
        "//third_party/beto_core/nearby/medium/wifi_utilities:wifi_utilities_test_utils",
        "//third_party/beto_core/nearby/nearby_core:nearby_core_testing",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/common/virtual_network:unified_protocol_common_virtual_network",
        "//third_party/rust/tempfile/v3:tempfile",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ],
)

check_dependencies(
    name = "nearby_core_test_utils_dependencies_test",
    of = [":nearby_core_test_utils"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv|devtools)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
