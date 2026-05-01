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

package(default_applicable_licenses = ["//third_party/beto_core:license"])

# Common dependencies for both np_discovery and np_discovery_dev.
COMMON_DEPS = [
    "//third_party/beto_core/nearby/crypto/crypto_provider",
    "//third_party/beto_core/nearby/crypto/crypto_provider_default",
    "//third_party/beto_core/nearby/presence/event_loop",
    "//third_party/beto_core/nearby/presence/np_adv",
    "//third_party/beto_core/nearby/presence/np_hkdf",
    "//third_party/rust/log/v0_4:log",
    "//third_party/rust/rand/v0_8:rand",
    "//third_party/rust/sha2/v0_10:sha2",
    "//third_party/rust/tokio/v1:tokio",
]

rust_library(
    name = "np_discovery",
    srcs = glob(["src/**"]),
    edition = "2021",
    visibility = ["//visibility:private"],
    deps = COMMON_DEPS + [
        "//third_party/beto_core/nearby/medium/ble",
    ],
)

rust_library(
    name = "np_discovery_dev",
    testonly = True,
    srcs = glob(["src/**"]),
    aliases = {
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
    },
    edition = "2021",
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = COMMON_DEPS + [
        "//third_party/beto_core/nearby/medium/ble:ble_test",
    ],
)

build_test(
    name = "build_test",
    targets = [
        ":np_discovery",
        ":np_discovery_dev",
    ],
)

rust_test(
    name = "np_discovery_test",
    crate = ":np_discovery_dev",
    crate_features = ["testing"],
    deps = [
        "//third_party/beto_core/nearby/presence/ldt_np_adv",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/rstest/v0_17:rstest",
        "//third_party/rust/serde/v1:serde",
        "//third_party/rust/serde_json/v1:serde_json",
    ],
)

check_dependencies(
    name = "np_discovery_dependencies_test",
    of = [":np_discovery"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
