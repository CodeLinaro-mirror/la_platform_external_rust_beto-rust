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
    default_visibility = ["//third_party/beto_core/nearby:__subpackages__"],
)

rust_library(
    name = "common",
    srcs = glob(["src/**/*.rs"]),
    deps = [
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/unified_protocol/up_adv",
        "//third_party/rust/thiserror/v2:thiserror",
    ],
)

check_dependencies(
    name = "common_dependencies_test",
    of = [":common"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
