# Copyright 2024 Google LLC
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
load("//java/com/google/devtools/staticanalysis/java/checker:build_defs.bzl", "android_library_with_nullness_check")
load("//mobile/build:build_defs.bzl", "android_jni_library")
load("//third_party/bazel_rules/rules_rust/rust:defs.bzl", "rust_library")
load("//tools/build_defs/build_test:build_test.bzl", "build_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//java/com/google/android/gmscore/integ/modules/nearby:__subpackages__",
        "//javatests/com/google/android/gmscore/integ/modules/nearby:__subpackages__",
        "//third_party/beto_core:__subpackages__",
    ],
)

rust_library(
    name = "np_java_ffi_rust",
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    edition = "2021",
    deps = [
        "//third_party/beto_core/common/handle_map",
        "//third_party/beto_core/common/pourover",
        "//third_party/beto_core/nearby/presence/array_view",
        "//third_party/beto_core/nearby/presence/np_adv",
        "//third_party/beto_core/nearby/presence/np_ffi_core",
        "//third_party/rust/jni/v0_21:jni",
        "//third_party/rust/tinyvec/v1:tinyvec",
    ],
)

# Library variant with crypto disabled. APIs that require crypto will return an
# error result. This is used for reduced code size when crypto is not needed.
rust_library(
    name = "np_java_ffi_rust_nocrypto",
    srcs = glob(
        include = ["src/**/*.rs"],
    ),
    aliases = {
        "//third_party/beto_core/nearby/presence/np_ffi_core:np_ffi_core_nocrypto": "np_ffi_core",
    },
    edition = "2021",
    deps = [
        "//third_party/beto_core/common/handle_map",
        "//third_party/beto_core/common/pourover",
        "//third_party/beto_core/nearby/presence/array_view",
        "//third_party/beto_core/nearby/presence/np_adv",
        "//third_party/beto_core/nearby/presence/np_ffi_core:np_ffi_core_nocrypto",
        "//third_party/rust/jni/v0_21:jni",
        "//third_party/rust/tinyvec/v1:tinyvec",
    ],
)

android_jni_library(
    name = "np_java_ffi_so",
    # Currently only used for testing.
    testonly = True,
    binary_name = "libnp_java_ffi.so",
    mergeable = True,
    deps = [
        ":np_java_ffi_rust",
        "//devtools/rust:rust_okay_here",
    ],
)

android_library_with_nullness_check(
    name = "np_java_ffi_java",
    srcs = glob(include = ["java/**/*.java"]),
    manifest = "AndroidManifest.xml",
    proguard_specs = ["used_by_native.pgcfg"],
    deps = [
        "//third_party/beto_core/common/cooperative_cleaner",
        "//third_party/java/androidx/annotation",
        "//third_party/java/checker_framework_annotations",
        "//third_party/java/error_prone:annotations",
    ],
)

android_library_with_nullness_check(
    name = "np_java_ffi",
    # Currently only used for testing. GmsCore requires native libraries to be specified in
    # `native_deps` of a `chimera_library`.
    testonly = True,
    data = [":np_java_ffi_so"],
    manifest = "AndroidManifest.xml",
    deps = [
        ":np_java_ffi_java",
        ":np_java_ffi_so",
    ],
)

build_test(
    name = "np_java_ffi_build_test",
    targets = [
        ":np_java_ffi_rust",
        ":np_java_ffi_rust_nocrypto",
        ":np_java_ffi_so",
        ":np_java_ffi",
    ],
)

check_dependencies(
    name = "np_java_ffi_rust_dependencies_test",
    of = [":np_java_ffi_rust"],
    only_depends_on_regexp = "^//(third_party|tools|buildenv)/",
    tags = [
        "manual",
        "noandroid",
        "notap",
    ],
)
