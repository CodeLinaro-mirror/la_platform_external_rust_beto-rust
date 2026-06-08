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

load("@bazel_skylib//rules:build_test.bzl", "build_test")
load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library")

package(
    default_applicable_licenses = ["//:license"],
)

rust_library(
    name = "device_info",
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
    ],
    proc_macro_deps = [
        "@crate_index//:async-trait",
    ],
    visibility = [
        "//:__subpackages__",
    ],
    deps = [
        "@crate_index//:cfg-if",
        "@crate_index//:lazy_static",
        "@crate_index//:log",
        "@crate_index//:thiserror",
        "@crate_index//:tokio",
    ] + select({
        "@platforms//os:ios": [
            "@crate_index//:dispatch2",
            "@crate_index//:objc2-ui-kit",
        ],
        "@platforms//os:macos": [
            "@crate_index//:objc2-foundation",
        ],
        "//conditions:default": [
            "@crate_index//:hostname",
        ],
    }),
)

rust_binary(
    name = "examples/device_info_dumper",
    srcs = ["examples/device_info_dumper.rs"],
    deps = [
        ":device_info",
    ],
)

build_test(
    name = "device_info_build_test",
    targets = [
        ":device_info",
        ":examples/device_info_dumper",
    ],
)
