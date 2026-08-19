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

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "nearby_nfc",
    srcs = [
        "src/api.rs",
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
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/thiserror/v2:thiserror",
    ],
    alwayslink = 1,
)
