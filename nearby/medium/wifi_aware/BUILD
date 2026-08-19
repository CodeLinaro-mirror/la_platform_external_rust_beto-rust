# Copyright 2026 Google LLC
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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "wifi_aware",
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android/ffi.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "std",
        "blaze",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
    ],
)

rust_test(
    name = "wifi_aware_test",
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android/ffi.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "std",
        "blaze",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
    ],
)

rust_library(
    name = "wifi_aware_test_utils",
    testonly = True,
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
        "src/virtual_aware.rs",
        "src/virtual_aware/device.rs",
        "src/virtual_aware/environment.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android/ffi.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "std",
        "blaze",
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/common/virtual_network:unified_protocol_common_virtual_network",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
    ],
)

check_dependencies(
    name = "wifi_aware_dependencies_test",
    of = [":wifi_aware"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
