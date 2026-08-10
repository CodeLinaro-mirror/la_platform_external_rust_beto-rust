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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_binary", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//visibility:public"],
)

licenses(["notice"])

rust_library(
    name = "http3",
    srcs = glob(["src/**/*.rs"]),
    crate_features = [
        "use_quiche_impl",
        "blaze",
    ],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/openssl:bssl_crypto",
        "//third_party/openssl:bssl_sys",
        "//third_party/openssl:bssl_tls",
        "//third_party/openssl:bssl_x509",
        "//third_party/rust/base64/v0_22:base64",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/octets/v0_3:octets",
        "//third_party/rust/quiche/v0_24:quiche",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/tempfile/v3:tempfile",
        "//third_party/rust/thiserror/v1:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_test(
    name = "http3_test",
    testonly = True,
    srcs = glob(["src/**/*.rs"]),
    crate_features = [
        "use_quiche_impl",
        "blaze",
    ],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/openssl:bssl_crypto",
        "//third_party/openssl:bssl_sys",
        "//third_party/openssl:bssl_tls",
        "//third_party/openssl:bssl_x509",
        "//third_party/rust/base64/v0_22:base64",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/octets/v0_3:octets",
        "//third_party/rust/quiche/v0_24:quiche",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/tempfile/v3:tempfile",
        "//third_party/rust/thiserror/v1:thiserror",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

check_dependencies(
    name = "http3_dependencies_test",
    of = [":http3"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)

rust_binary(
    name = "perf_harness",
    srcs = ["src/perf_harness.rs"],
    crate_features = [
        "use_quiche_impl",
        "blaze",
    ],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        ":http3",
        "//third_party/rust/tokio/v1:tokio",
    ],
)
