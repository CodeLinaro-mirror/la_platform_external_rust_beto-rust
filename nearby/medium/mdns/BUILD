# Copyright 2025 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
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
    name = "mdns",
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": glob(["src/platform/android/*.rs"]),
        "//conditions:default": glob(["src/platform/mdns_sd/*.rs"]),
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "default",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_stream/v0_1:tokio_stream",
    ] + select({
        "//third_party/bazel_platforms/os:android": [],
        "//conditions:default": ["//third_party/rust/mdns_sd/v0_18:mdns_sd"],
    }),
)

rust_library(
    name = "mdns_test",
    testonly = True,
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
        "src/virtual_mdns.rs",
    ] + glob([
        "src/virtual_mdns/*.rs",
    ]) + select({
        "//third_party/bazel_platforms/os:android": glob(["src/platform/android/*.rs"]),
        "//conditions:default": glob(["src/platform/mdns_sd/*.rs"]),
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "default",
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/common/virtual_network:unified_protocol_common_virtual_network",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_stream/v0_1:tokio_stream",
    ] + select({
        "//third_party/bazel_platforms/os:android": [],
        "//conditions:default": ["//third_party/rust/mdns_sd/v0_18:mdns_sd"],
    }),
)

check_dependencies(
    name = "mdns_dependencies_test",
    of = [":mdns"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
