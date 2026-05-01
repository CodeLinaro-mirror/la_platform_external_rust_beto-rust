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

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test")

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
    deps = [
        "//third_party/rust/env_logger/v0_11:env_logger",
    ],
)

rust_test(
    name = "integration_tests",
    srcs = ["tests/integration_tests.rs"],
    crate_features = ["use_rfc7252_impl"],
    edition = "2021",
    deps = [
        ":up_coap",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/uuid/v1:uuid",
    ],
)
