# Copyright 2025 Google LLC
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
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library", "rust_test_suite")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

ANDROID_DEPENDENCIES = [
    "//third_party/rust/android_logger/v0_13:android_logger",
    "//third_party/rust/jni/v0_21:jni",
]

rust_library(
    name = "ip_network",
    srcs = [
        "src/api.rs",
        "src/lib.rs",
        "src/platform.rs",
    ] + select({
        "//third_party/bazel_platforms/os:android": ["src/platform/android.rs"] + glob([
            "src/platform/android/*.rs",
        ]),
        "//conditions:default": [],
    }),
    compile_data = [
        "Cargo.toml",
    ],
    crate_features = [
        "default",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:uniffi",
        "//third_party/rust/cfg_if/v1:cfg_if",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
        "//third_party/rust/tokio/v1:tokio",
        "//third_party/rust/tokio_stream/v0_1:tokio_stream",
    ] + select({
        "//devtools/rust/platforms:android-aarch64": ANDROID_DEPENDENCIES,
        "//devtools/rust/platforms:android-arm": ANDROID_DEPENDENCIES,
        "//devtools/rust/platforms:android-riscv64": ANDROID_DEPENDENCIES,
        "//devtools/rust/platforms:android-x86": ANDROID_DEPENDENCIES,
        "//devtools/rust/platforms:android-x86_64": ANDROID_DEPENDENCIES,
        "//conditions:default": [],
    }),
)

rust_test_suite(
    name = "ip_network_test",
    size = "small",
    srcs = glob(["tests/*.rs"]),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    deps = [
        ":ip_network",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/tokio/v1:tokio",
    ],
)

check_dependencies(
    name = "ip_network_dependencies_test",
    of = [":ip_network"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
