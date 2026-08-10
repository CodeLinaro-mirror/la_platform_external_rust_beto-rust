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

# TODO: b/411712484 - Add Windows build support.

load("//devtools/deps/check:deps_check.bzl", "check_dependencies")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_binary", "rust_library")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "device_info",
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    edition = "2024",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/lazy_static/v1:lazy_static",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ] + select({
        "//third_party/bazel_platforms/os:android": [
            "//third_party/rust/android_system_properties/v0_1:android_system_properties",
            "//third_party/rust/hostname/v0_4:hostname",
        ],
        "//third_party/bazel_platforms/os:ios": [
            "//third_party/rust/dispatch2/v0_3:dispatch2",
            "//third_party/rust/objc2_ui_kit/v0_3:objc2_ui_kit",
        ],
        "//third_party/bazel_platforms/os:macos": [
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": ["//third_party/rust/hostname/v0_4:hostname"],
    }),
)

rust_binary(
    name = "examples/device_info_dumper",
    srcs = ["examples/device_info_dumper.rs"],
    deps = [
        ":device_info",
        "//devtools/rust:rust_okay_here",
    ],
)

build_test(
    name = "device_info_build_test",
    targets = [
        ":device_info",
        ":examples/device_info_dumper",
    ],
)

check_dependencies(
    name = "device_info_dependencies_test",
    of = [":device_info"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
