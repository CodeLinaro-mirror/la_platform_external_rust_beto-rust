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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//visibility:public"],
)

rust_library(
    name = "keystore",
    srcs = glob(["src/**"]),
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/serde_derive/v1:serde_derive",
    ],
    deps = [
        "//third_party/beto_core/common/storage",
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/rust/hex/v0_4:hex",
        "//third_party/rust/serde/v1:serde",
        "//third_party/rust/serde_json/v1:serde_json",
        "//third_party/rust/thiserror/v2:thiserror",
    ],
)

check_dependencies(
    name = "keystore_dependencies_test",
    of = [":keystore"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)

rust_test(
    name = "keystore_test",
    crate = ":keystore",
    deps = [
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/rust/serial_test/v3:serial_test",
    ],
)
