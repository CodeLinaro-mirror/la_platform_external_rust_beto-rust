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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//third_party/beto_core/nearby:__subpackages__"],
)

rust_library(
    name = "unified_protocol_common",
    srcs = glob(["src/**/*.rs"]),
    crate_root = "src/lib.rs",
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/unified_protocol/ssh_filter",
        "//third_party/beto_core/nearby/unified_protocol/up_adv",
        "//third_party/rust/crossbeam/v0_8:crossbeam",
        "//third_party/rust/libc/v0_2:libc",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ],
)

rust_test(
    name = "unified_protocol_common_test",
    crate = ":unified_protocol_common",
)

check_dependencies(
    name = "unified_protocol_common_dependencies_test",
    of = [":unified_protocol_common"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
