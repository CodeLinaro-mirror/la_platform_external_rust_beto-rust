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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test_suite")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "event_loop",
    srcs = [
        "src/lib.rs",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_test_suite(
    name = "integration_suite",
    size = "small",
    srcs = glob(["tests/*.rs"]),
    deps = [
        ":event_loop",
        "//third_party/rust/rstest/v0_17:rstest",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

build_test(
    name = "build_test",
    targets = [
        ":event_loop",
    ],
)

check_dependencies(
    name = "event_loop_dependencies_test",
    of = [":event_loop"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
