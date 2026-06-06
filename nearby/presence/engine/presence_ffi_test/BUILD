# Copyright 2020 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

load("//third_party/bazel_rules/rules_cc/cc:cc_library.bzl", "cc_library")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "np_discovery_ffi_dev",
    testonly = True,
    srcs = ["src/lib.rs"],
    aliases = {
        "//third_party/beto_core/nearby/medium/ble:ble_test": "ble",
    },
    visibility = ["//visibility:private"],
    deps = [
        ":np_discovery_ffi_c",
        "//third_party/beto_core/nearby/medium/ble:ble_test",
        "//third_party/beto_core/nearby/presence/engine/presence_rust:np_discovery_dev",
    ],
)

cc_library(
    name = "np_discovery_ffi_c",
    srcs = ["src/presence_ffi_test.c"],
    hdrs = ["src/endpoint_info_ffi.h"],
    compatible_with = ["//buildenv/target:non_prod"],
)

build_test(
    name = "build_test",
    targets = [
        ":np_discovery_ffi_dev",
    ],
)

rust_test(
    name = "np_discovery_ffi_dev_test",
    crate = ":np_discovery_ffi_dev",
    crate_features = ["testing"],
)
