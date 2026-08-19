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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//visibility:public"],
)

rust_library(
    name = "up_wire_proto",
    srcs = glob(["src/**/*.rs"]),
    crate_features = ["blaze"],
    deps = [
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/beto_core/nearby/unified_protocol/up_wire_proto/proto:up_wire_rust_proto",
        "//third_party/beto_core/nearby/unified_protocol/up_wire_proto/proto:up_wire_v0_3_rust_proto",
        "//third_party/protobuf/rust:protobuf",
    ],
)

check_dependencies(
    name = "up_wire_proto_dependencies_test",
    of = [":up_wire_proto"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv|base|util|strings|net|security|concurrent|i18n|prodkernel|stats|testing|devtools|turquoise|borg)",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
