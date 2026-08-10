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
    name = "identity_provider",
    srcs = glob(["src/**"]),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_library(
    name = "identity_provider_test_utils",
    testonly = True,
    srcs = glob(["src/**"]),
    crate_features = ["test-utils"],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/identity/credential_proto",
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/mockall/v0_13:mockall",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

check_dependencies(
    name = "identity_provider_dependencies_test",
    of = [":identity_provider"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
