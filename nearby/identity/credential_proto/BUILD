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

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
)

rust_library(
    name = "credential_proto",
    srcs = [
        "src/lib.rs",
    ],
    crate_features = ["blaze"],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/nearby/identity/credential_proto/proto:credential_rust_proto",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
    ],
)

check_dependencies(
    name = "credential_proto_dependencies_test",
    of = [":credential_proto"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
