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

load("//devtools/deps/check:deps_check.bzl", "check_dependencies")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")
load("//third_party/protobuf/bazel:proto_library.bzl", "proto_library")
load("//third_party/protobuf/rust:defs.bzl", "rust_proto_library")
load("//tools/build_defs/proto/cpp:cc_proto_library.bzl", "cc_proto_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//third_party/beto_core:__subpackages__"],
)

proto_library(
    name = "core_analytics_proto_lib",
    srcs = [
        "beto_core_log.proto",
        "unified_protocol_atoms.proto",
    ],
    strip_import_prefix = "/third_party/beto_core/nearby/nearby_core/src/analytics/proto",
)

cc_proto_library(
    name = "core_analytics_cc_proto",
    deps = [":core_analytics_proto_lib"],
)

rust_proto_library(
    name = "core_analytics_rust_proto",
    deps = [":core_analytics_proto_lib"],
)

rust_library(
    name = "core_analytics_proto",
    srcs = [
        "src/lib.rs",
    ],
    crate_features = ["blaze"],
    deps = [
        ":core_analytics_rust_proto",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
    ],
)

check_dependencies(
    name = "core_analytics_proto_dependencies_test",
    of = [":core_analytics_proto"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
