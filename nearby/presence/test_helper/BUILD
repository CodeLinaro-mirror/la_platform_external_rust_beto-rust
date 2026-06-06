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

load("//devtools/deps/check:deps_check.bzl", "check_dependencies")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "test_helper",
    testonly = 1,
    srcs = glob(
        include = ["**/*.rs"],
        exclude = [
        ],
    ),
    crate_features = ["std"],
    edition = "2021",
    rustc_flags = [
        "--cfg=blaze",
    ],
    visibility = [
        "//third_party/beto_core/nearby:__subpackages__",
    ],
    deps = [
        "//third_party/bazel_rules/rules_rust/tools/runfiles",
        "//third_party/rust/hex/v0_4:hex",
        "//third_party/rust/itertools/v0_12:itertools",
        "//third_party/rust/serde_json/v1:serde_json",
    ],
)

check_dependencies(
    name = "test_helper_dependencies_test",
    of = [":test_helper"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
