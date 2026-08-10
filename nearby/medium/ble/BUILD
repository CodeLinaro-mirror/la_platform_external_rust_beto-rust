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
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "ble",
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
    ] + glob([
        "src/api/*.rs",
    ]) + select({
        "//third_party/bazel_platforms/os:android": ["src/platform/android.rs"] + glob([
            "src/platform/android/*.rs",
        ]),
        "//third_party/bazel_platforms/os:ios": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:macos": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": ["src/platform/windows.rs"] + glob([
            "src/platform/windows/*.rs",
        ]),
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/bitflags/v2:bitflags",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/hex/v0_4:hex",
        ],
        "//third_party/bazel_platforms/os:ios": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": [],
    }),
)

rust_library(
    name = "ble_test",
    testonly = True,
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
        "src/platform/fake.rs",
        "src/platform/mock.rs",
        "src/platform/tests.rs",
        "src/platform/tests/virtual_ble_tests.rs",
        "src/virtual_ble.rs",
    ] + glob([
        "src/api/*.rs",
        "src/virtual_ble/*.rs",
        "tests/*.rs",
    ]) + select({
        "//third_party/bazel_platforms/os:android": ["src/platform/android.rs"] + glob(
            [
                "src/platform/android/*.rs",
                "src/platform/tests/*.rs",
            ],
            exclude = ["src/platform/tests/virtual_ble_tests.rs"],
        ),
        "//third_party/bazel_platforms/os:ios": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:macos": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": ["src/platform/windows.rs"] + glob([
            "src/platform/windows/*.rs",
        ]),
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "testing",
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/bitflags/v2:bitflags",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/crossbeam/v0_8:crossbeam",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/hex/v0_4:hex",
        ],
        "//third_party/bazel_platforms/os:ios": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": [],
    }),
)

rust_test(
    name = "ble_unit_test",
    testonly = True,
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
        "src/platform/fake.rs",
        "src/platform/mock.rs",
        "src/platform/tests.rs",
        "src/platform/tests/virtual_ble_tests.rs",
        "src/virtual_ble.rs",
    ] + glob([
        "src/api/*.rs",
        "src/virtual_ble/*.rs",
        "tests/*.rs",
    ]) + select({
        "//third_party/bazel_platforms/os:android": ["src/platform/android.rs"] + glob(
            [
                "src/platform/android/*.rs",
                "src/platform/tests/*.rs",
            ],
            exclude = ["src/platform/tests/virtual_ble_tests.rs"],
        ),
        "//third_party/bazel_platforms/os:ios": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:macos": ["src/platform/macos.rs"] + glob([
            "src/platform/macos/*.rs",
        ]),
        "//third_party/bazel_platforms/os:windows": ["src/platform/windows.rs"] + glob([
            "src/platform/windows/*.rs",
        ]),
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "testing",
        "test-utils",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/bitflags/v2:bitflags",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/crossbeam/v0_8:crossbeam",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/hex/v0_4:hex",
        ],
        "//third_party/bazel_platforms/os:ios": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/apple_frameworks:CoreBluetooth",
            "//third_party/apple_frameworks:Foundation",
            "//third_party/beto_core/nearby/common/ascii85",
            "//third_party/rust/base64/v0_22:base64",
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/hex/v0_4:hex",
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_core_bluetooth/v0_3:objc2_core_bluetooth",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": [],
    }),
)

build_test(
    name = "ble_build_test",
    targets = [
        ":ble",
    ],
)

check_dependencies(
    name = "ble_dependencies_test",
    of = [":ble"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
