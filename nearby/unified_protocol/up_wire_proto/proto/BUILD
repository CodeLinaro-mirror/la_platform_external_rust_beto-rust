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

load("//third_party/protobuf/bazel:proto_library.bzl", "proto_library")
load("//third_party/protobuf/rust:defs.bzl", "rust_proto_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//visibility:public"],
)

proto_library(
    name = "up_wire_proto",
    srcs = [
        "control_frame.proto",
    ],
    compatible_with = ["//buildenv/target:non_prod"],
    deps = [],
)

rust_proto_library(
    name = "up_wire_rust_proto",
    compatible_with = ["//buildenv/target:non_prod"],
    deps = [":up_wire_proto"],
)

proto_library(
    name = "up_wire_v0_3_proto",
    srcs = [
        "control_frame_v0_3.proto",
    ],
    compatible_with = ["//buildenv/target:non_prod"],
    deps = [],
)

rust_proto_library(
    name = "up_wire_v0_3_rust_proto",
    compatible_with = ["//buildenv/target:non_prod"],
    deps = [":up_wire_v0_3_proto"],
)
