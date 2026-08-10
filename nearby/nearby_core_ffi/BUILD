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
load("//third_party/beto_core/nearby/uniffi_bindgen:uniffi.bzl", "uniffi_kotlin_android_bindings", "uniffi_kotlin_bindings", "uniffi_ios_bindings")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

exports_files(glob(["src/**/*.rs"]) + ["Cargo.toml"])

config_setting(
    name = "v0_3_enabled",
    flag_values = {"//third_party/beto_core/nearby:enable_v0_3": "true"},
)

exports_files(["Cargo.toml"])

filegroup(
    name = "rust_sources",
    srcs = [
        "src/api.rs",
        "src/identity_adapter.rs",
        "src/identity_types.rs",
        "src/lib.rs",
        "src/types.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "src/android.rs",
            "src/android/blocking_ring_buffer.rs",
            "src/android/body_reader.rs",
            "src/android/file_io.rs",
            "src/android/socket_io.rs",
            "src/android/socket_jni.rs",
        ],
        "//third_party/bazel_platforms/os:ios": ["src/ios.rs"],
        "//third_party/bazel_platforms/os:macos": ["src/ios.rs"],
        "//conditions:default": [],
    }),
    visibility = ["//third_party/beto_core/nearby:__subpackages__"],
)

rust_library(
    name = "betocore",
    srcs = [":rust_sources"],
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = select({
        ":v0_3_enabled": ["v0_3"],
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
            "//third_party/rust/env_logger/v0_11:env_logger",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/beto_core/nearby/medium/ble",
            "//third_party/beto_core/nearby/medium/mdns",
            "//third_party/rust/env_logger/v0_11:env_logger",
        ],
        "//conditions:default": [],
    }),
)

rust_library(
    name = "uniffi",
    srcs = ["nearby_uniffi/lib.rs"],
    proc_macro_deps = ["//third_party/rust/uniffi_macros/v0_31:uniffi_macros"],
    deps = ["//third_party/rust/uniffi_core/v0_31:uniffi_core"],
)

uniffi_kotlin_android_bindings(
    name = "betocore_kotlin_android",
    library = "//third_party/beto_core/nearby/nearby_core_ffi/shared:betocore",
    package_mapping = {
        "betocore": "com.google.android.gms.nearby.betocore.ffi",
        "ble": "com.google.android.gms.nearby.medium.ble.ffi",
        "mdns": "com.google.android.gms.nearby.medium.mdns.ffi",
        "nearby_nfc": "com.google.android.gms.nearby.medium.nfc.ffi",
        "wifi_aware": "com.google.android.gms.nearby.medium.wifiaware.ffi",
        "wifi_direct": "com.google.android.gms.nearby.medium.wifidirect.ffi",
        "wifi_utilities": "com.google.android.gms.nearby.medium.wifiutilities.ffi",
    },
    deps = [
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)

uniffi_kotlin_bindings(
    name = "betocore_kotlin_default",
    lib_name = "betocore",
    library = "//third_party/beto_core/nearby/nearby_core_ffi/shared:betocore",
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
    name = "betocore_dependencies_test",
    of = [":betocore"],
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
    library = ":betocore",
    library_evolution = True,
    module_name = "betocoreFFI",
    visibility = [
        "//third_party/beto_core/nearby/apps:__subpackages__",
        "//third_party/cross_device_sdk:__subpackages__",
    ],
)

rust_test(
    name = "nearby_core_ffi_test",
    srcs = glob(["src/**/*.rs"]),
    aliases = {
        "//third_party/beto_core/common/storage:storage_test_fake": "storage",
        "//third_party/beto_core/nearby/identity/identity_codec:identity_codec_test_utils": "identity_codec",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils": "identity_manager",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils": "identity_provider",
        "//third_party/beto_core/nearby/nearby_core:nearby_core_testing": "nearby_core",
    },
    compile_data = [
        "Cargo.toml",
    ],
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
    deps = [
        ":uniffi",
        "//third_party/beto_core/common/storage:storage_test_fake",
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/identity/identity_manager:identity_manager_test_utils",
        "//third_party/beto_core/nearby/identity/identity_provider:identity_provider_test_utils",
        "//third_party/beto_core/nearby/medium/nfc:nearby_nfc",
        "//third_party/beto_core/nearby/nearby_core:nearby_core_testing",
        "//third_party/beto_core/nearby/nearby_core/src/analytics/proto:core_analytics_proto",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/shm_ringbuffer",
        "//third_party/protobuf/rust:protobuf",
        "//third_party/rust/anyhow/v1:anyhow",
        "//third_party/rust/libc/v0_2:libc",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/tempfile/v3:tempfile",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
        "//third_party/rust/url/v2:url",
    ],
)
