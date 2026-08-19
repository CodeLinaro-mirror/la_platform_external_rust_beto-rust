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
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "storage",
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    crate_features = [
        "database_storage",
        "blaze",
    ] + select({
        # Enable SQLite storage backend for Apple (iOS/macOS) targets.
        "//tools/cc_target_os:apple": ["sqlite"],
        "//conditions:default": [],
    }),
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/rust/directories/v5:directories",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
    ] + select({
        "//tools/cc_target_os:apple": [
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
            "//third_party/rust/rusqlite/v0_32:rusqlite",
        ],
        "//conditions:default": ["//third_party/rust/serde_json/v1:serde_json"],
    }),
)

rust_library(
    name = "storage_with_sqlite",
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    crate_features = [
        "database_storage",
        "sqlite",
        "blaze",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/rust/directories/v5:directories",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/rusqlite/v0_32:rusqlite",
        "//third_party/rust/thiserror/v2:thiserror",
    ] + select({
        "//tools/cc_target_os:apple": [
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": ["//third_party/rust/serde_json/v1:serde_json"],
    }),
)

rust_library(
    name = "storage_test_fake",
    testonly = True,
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    crate_features = [
        "database_storage",
        "blaze",
        "test-fake",
    ],
    proc_macro_deps = [
        "//third_party/rust/async_trait/v0_1:async_trait",
    ],
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        "//third_party/rust/directories/v5:directories",
        "//third_party/rust/futures/v0_3:futures",
        "//third_party/rust/log/v0_4:log",
        "//third_party/rust/thiserror/v2:thiserror",
    ] + select({
        "//tools/cc_target_os:apple": [
            "//third_party/rust/objc2/v0_6:objc2",
            "//third_party/rust/objc2_foundation/v0_3:objc2_foundation",
        ],
        "//conditions:default": ["//third_party/rust/serde_json/v1:serde_json"],
    }),
)

rust_test(
    name = "storage_impl_tests",
    size = "small",
    srcs = ["tests/storage_impl_tests.rs"],
    rustc_flags = [
        "--cfg=blaze",
    ],
    deps = [
        ":storage",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
    ],
)

rust_test(
    name = "database_storage_tests",
    size = "small",
    srcs = ["tests/database_storage_tests.rs"],
    aliases = {
        ":storage_with_sqlite": "storage",
    },
    rustc_flags = [
        "--cfg=blaze",
    ],
    deps = [
        ":storage_with_sqlite",
        "//third_party/rust/env_logger/v0_11:env_logger",
        "//third_party/rust/log/v0_4:log",
    ],
)

build_test(
    name = "storage_build_test",
    targets = [
        ":storage",
        ":storage_with_sqlite",
    ],
)

check_dependencies(
    name = "storage_dependencies_test",
    of = [":storage"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
