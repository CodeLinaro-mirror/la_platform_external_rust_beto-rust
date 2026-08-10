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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "wifi_utilities",
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
        "src/virtual_wifi.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android_jni.rs",
        ] + glob([
            "src/platform/android/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": [
            "src/platform/windows.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
            "//third_party/rust/jni/v0_22:jni",
        ],
        "//conditions:default": [],
    }),
)

rust_library(
    name = "wifi_utilities_test_utils",
    testonly = True,
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
        "src/virtual_wifi.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android_jni.rs",
        ] + glob([
            "src/platform/android/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": [
            "src/platform/windows.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
            "//third_party/rust/jni/v0_22:jni",
        ],
        "//conditions:default": [],
    }),
)

rust_test(
    name = "wifi_utilities_test",
    srcs = [
        "src/lib.rs",
        "src/platform.rs",
        "src/platform/tests.rs",
        "src/platform/tests/virtual_wifi_tests.rs",
        "src/virtual_wifi.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/platform/android.rs",
            "src/platform/android_jni.rs",
            "src/platform/tests/android_tests.rs",
        ] + glob([
            "src/platform/android/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": [
            "src/platform/windows.rs",
        ],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/serial_test/v3:serial_test",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
            "//third_party/rust/jni/v0_22:jni",
        ],
        "//conditions:default": [],
    }),
)

check_dependencies(
    name = "wifi_utilities_dependencies_test",
    of = [":wifi_utilities"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv|devtools)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
