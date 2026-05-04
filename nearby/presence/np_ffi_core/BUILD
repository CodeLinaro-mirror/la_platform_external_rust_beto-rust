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

load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

rust_library(
    name = "np_ffi_core",
    srcs = glob(
        include = ["**/*.rs"],
        exclude = [
        ],
    ),
    compatible_with = ["//buildenv/target:non_prod"],
    crate_features = [
        "crypto_provider/raw_private_key_permit",
        "rustcrypto",
    ],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/strum_macros/v0_26:strum_macros",
    ],
    rustc_flags = [
        "--cap-lints=allow",
    ],
    visibility = [
        "//third_party/beto_core/nearby/presence:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/common/handle_map",
        "//third_party/beto_core/common/lock_adapter",
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/beto_core/nearby/crypto/crypto_provider_default",
        "//third_party/beto_core/nearby/presence/array_view",
        "//third_party/beto_core/nearby/presence/ldt_np_adv",
        "//third_party/beto_core/nearby/presence/np_adv",
        "//third_party/beto_core/nearby/presence/np_adv_dynamic",
        "//third_party/beto_core/nearby/presence/np_hkdf",
        "//third_party/rust/lazy_static/v1:lazy_static",
        "//third_party/rust/strum/v0_26:strum",
        "//third_party/rust/tinyvec/v1:tinyvec",
    ],
)

# Library variant with crypto disabled. APIs that require crypto will return an
# error result. This is used for reduced code size when crypto is not needed.
rust_library(
    name = "np_ffi_core_nocrypto",
    srcs = glob(
        include = ["**/*.rs"],
        exclude = [
        ],
    ),
    crate_features = [
        "crypto_provider/raw_private_key_permit",
        "nocrypto",
    ],
    edition = "2021",
    proc_macro_deps = [
        "//third_party/rust/strum_macros/v0_26:strum_macros",
    ],
    rustc_flags = [
        "--cap-lints=allow",
    ],
    visibility = [
        "//third_party/beto_core/nearby/presence:__subpackages__",
    ],
    deps = [
        "//third_party/beto_core/common/handle_map",
        "//third_party/beto_core/common/lock_adapter",
        "//third_party/beto_core/nearby/crypto/crypto_provider",
        "//third_party/beto_core/nearby/crypto/crypto_provider_stubs",
        "//third_party/beto_core/nearby/presence/array_view",
        "//third_party/beto_core/nearby/presence/ldt_np_adv",
        "//third_party/beto_core/nearby/presence/np_adv",
        "//third_party/beto_core/nearby/presence/np_adv_dynamic",
        "//third_party/beto_core/nearby/presence/np_hkdf",
        "//third_party/rust/lazy_static/v1:lazy_static",
        "//third_party/rust/strum/v0_26:strum",
        "//third_party/rust/tinyvec/v1:tinyvec",
    ],
)

build_test(
    name = "np_ffi_core_build_test",
    targets = [
        ":np_ffi_core",
    ],
)
