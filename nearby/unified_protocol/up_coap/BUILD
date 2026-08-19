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

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_binary", "rust_library", "rust_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//third_party/beto_core:__subpackages__"],
)

licenses(["notice"])

rust_library(
    name = "up_coap",
    srcs = glob(["src/**/*.rs"]),
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/unified_protocol/common:unified_protocol_common",
        "//third_party/rust/bytes/v1:bytes",
        "//third_party/rust/coap/v0_24:coap",
        "//third_party/rust/coap_lite/v0_13:coap_lite",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/rand/v0_8:rand",
        "//third_party/rust/thiserror/v1:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_util/v0_7:tokio_util",
        "//third_party/rust/uuid/v1:uuid",
    ],
)

rust_test(
    name = "up_coap_test",
    crate = ":up_coap",
    crate_features = ["use_rfc7252_impl"],
    deps = [
        "//third_party/rust/env_logger/v0_11:env_logger",
    ],
)

rust_test(
    name = "integration_tests",
    srcs = ["tests/integration_tests.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ],
)

rust_binary(
    name = "client",
    srcs = ["examples/client.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_binary(
    name = "server",
    srcs = ["examples/server.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_binary(
    name = "rfc8323_client",
    srcs = ["examples/rfc8323_client.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_binary(
    name = "rfc8323_server",
    srcs = ["examples/rfc8323_server.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_test(
    name = "rfc8323_concurrency_test",
    srcs = ["tests/rfc8323_concurrency_test.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_test(
    name = "tcp_integration_tests",
    srcs = ["tests/tcp_integration_tests.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

rust_test(
    name = "rfc8323_e2e_tests",
    srcs = ["tests/rfc8323_e2e_tests.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/tokio/v1:tokio",
    ],
)
