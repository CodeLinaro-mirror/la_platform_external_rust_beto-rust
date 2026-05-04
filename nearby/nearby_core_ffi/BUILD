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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_shared_library")
load("//third_party/beto_core/nearby/uniffi_bindgen:uniffi.bzl", "uniffi_kotlin_android_bindings", "uniffi_kotlin_bindings", "uniffi_ios_bindings")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

config_setting(
    name = "encrypted_identity_enabled",
    flag_values = {"//third_party/beto_core/nearby:enable_encrypted_identity": "True"},
)

rust_library(
    name = "betocore_lib",
    srcs = [
        "src/identity_adapter.rs",
        "src/identity_types.rs",
        "src/lib.rs",
        "src/types.rs",
        "src/v2.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": ["src/android.rs"],
        "//third_party/bazel_platforms/os:ios": ["src/ios.rs"],
        "//third_party/bazel_platforms/os:macos": ["src/ios.rs"],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = select({
        ":encrypted_identity_enabled": ["encrypted_identity"],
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
        ":uniffi",
        "//third_party/beto_core/common/storage",
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/identity/identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider",
        "//third_party/beto_core/nearby/medium/wifi_utilities",
        "//third_party/beto_core/nearby/nearby_core",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/ip_network",
            "//third_party/beto_core/nearby/medium/mdns",
            "//third_party/beto_core/nearby/medium/wifi_aware",
            "//third_party/beto_core/nearby/medium/wifi_direct",
            "//third_party/rust/android_logger/v0_13:android_logger",
            "//third_party/rust/jni/v0_21:jni",
        ],
        "//conditions:default": [],
    }),
)

rust_library(
    name = "uniffi",
    srcs = ["nearby_uniffi/lib.rs"],
    proc_macro_deps = ["//third_party/rust/uniffi_macros/v0_29:uniffi_macros"],
    deps = ["//third_party/rust/uniffi_core/v0_29:uniffi_core"],
)

rust_shared_library(
    name = "betocore",
    srcs = [
        "src/identity_adapter.rs",
        "src/identity_types.rs",
        "src/lib.rs",
        "src/types.rs",
        "src/v2.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": ["src/android.rs"],
        "//third_party/bazel_platforms/os:ios": ["src/ios.rs"],
        "//third_party/bazel_platforms/os:macos": ["src/ios.rs"],
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = select({
        ":encrypted_identity_enabled": ["encrypted_identity"],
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
        ":uniffi",
        "//third_party/beto_core/common/storage",
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/identity/identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider",
        "//third_party/beto_core/nearby/medium/wifi_utilities",
        "//third_party/beto_core/nearby/nearby_core",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/ip_network",
            "//third_party/beto_core/nearby/medium/mdns",
            "//third_party/beto_core/nearby/medium/wifi_aware",
            "//third_party/beto_core/nearby/medium/wifi_direct",
            "//third_party/rust/android_logger/v0_13:android_logger",
            "//third_party/rust/jni/v0_21:jni",
        ],
        "//conditions:default": [],
    }),
    alwayslink = 1,
)

uniffi_kotlin_android_bindings(
    name = "betocore_kotlin_android",
    library = ":betocore",
    package_mapping = {
        "betocore": "com.google.android.gms.nearby.betocore.ffi",
        "ble": "com.google.android.gms.nearby.medium.ble.ffi",
        "mdns": "com.google.android.gms.nearby.medium.mdns.ffi",
        "wifi_aware": "com.google.android.gms.nearby.medium.wifiaware.ffi",
        "wifi_direct": "com.google.android.gms.nearby.medium.wifidirect.ffi",
        "ip_network": "com.google.android.gms.nearby.medium.ipnetwork.ffi",
        "wifi_utilities": "com.google.android.gms.nearby.medium.wifiutilities.ffi",
    },
    deps = [
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)

uniffi_kotlin_bindings(
    name = "betocore_kotlin_default",
    lib_name = "betocore",
    library = ":betocore",
    deps = [
        "//third_party/kotlin/kotlinx_coroutines",
    ],
)

# Blaze macros don't support select on android_library, so we need to wrap it in a regular alias.
alias(
    name = "betocore_kotlin",
    actual = select({
        "//third_party/bazel_platforms/os:android": ":betocore_kotlin_android",
        "//conditions:default": ":betocore_kotlin_default",
    }),
)

check_dependencies(
    name = "betocore_lib_dependencies_test",
    of = [":betocore_lib"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)

uniffi_ios_bindings(
    name = "betocore_ios",
    framework_deps = [],
    lib_name = "betocore",
    library = ":betocore_lib",
    module_name = "betocoreFFI",
    visibility = ["//third_party/cross_device_sdk:__subpackages__"],
)
