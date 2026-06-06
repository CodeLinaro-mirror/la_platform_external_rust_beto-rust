# Copyright 2022 Google LLC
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

load("//third_party/bazel_rules/rules_cc/cc:cc_library.bzl", "cc_library")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "np_c_ffi_rust",
    srcs = glob(
        include = ["**/*.rs"],
        exclude = [
        ],
    ),
    compatible_with = ["//buildenv/target:non_prod"],
    crate_features = ["std"],
    edition = "2021",
    rustc_flags = [
        "--cap-lints=allow",
    ],
    visibility = [
        "//visibility:private",
    ],
    deps = [
        "//third_party/beto_core/common/lock_adapter",
        "//third_party/beto_core/nearby/presence/np_ffi_core",
    ],
)

cc_library(
    name = "np_c_ffi",
    hdrs = [
        "include/cpp/np_cpp_ffi_functions.h",
        "include/cpp/np_cpp_ffi_types.h",
    ],
    compatible_with = ["//buildenv/target:non_prod"],
    visibility = [
        "//third_party/beto_core/nearby/presence:__subpackages__",
    ],
    deps = [
        ":np_c_ffi_rust",
    ],
)

cc_library(
    name = "np_c_ffi_types",
    hdrs = ["include/cpp/np_cpp_ffi_types.h"],
    compatible_with = ["//buildenv/target:non_prod"],
    visibility = [
        "//third_party/beto_core/nearby/presence:__subpackages__",
        "//third_party/nearby/presence:__subpackages__",
    ],
)

build_test(
    name = "np_c_ffi_build_test",
    targets = [
        ":np_c_ffi",
    ],
)
