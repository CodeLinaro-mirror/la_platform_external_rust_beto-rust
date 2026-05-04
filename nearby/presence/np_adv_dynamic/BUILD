# Copyright 2023 Google LLC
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

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "np_adv_dynamic",
    srcs = glob(
        include = ["**/*.rs"],
    ),
    compatible_with = ["//buildenv/target:non_prod"],
    edition = "2021",
    rustc_flags = [
        "--cap-lints=allow",
    ],
    visibility = [
        "//third_party/beto_core/nearby/presence:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/beto_core/nearby/presence/array_view",
        "//third_party/beto_core/nearby/presence/np_adv",
        "//third_party/beto_core/nearby/presence/sink",
        "//third_party/rust/thiserror/v2:thiserror",
    ],
)
