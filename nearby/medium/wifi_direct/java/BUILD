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

load("//third_party/protobuf/bazel:java_lite_proto_library.bzl", "java_lite_proto_library")
load("//third_party/protobuf/bazel:proto_library.bzl", "proto_library")
load("//tools/build_defs/android:rules.bzl", "android_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = [
        "//java/com/google/android/gmscore:gmscore_packages",
        "//third_party/beto_core:__subpackages__",
    ],
)

proto_library(
    name = "wifi_direct_ffi_proto",
    srcs = ["wifidirectffi/src/main/proto/wifi_direct_ffi.proto"],
)

java_lite_proto_library(
    name = "wifi_direct_ffi_java_proto_lite",
    deps = [":wifi_direct_ffi_proto"],
)

android_library(
    name = "wifi_direct_java",
    srcs = glob(["wifidirectffi/src/main/java/**/*.java"]),
    disable_lint_checks = ["NewApi"],
    deps = [
        ":wifi_direct_ffi_java_proto_lite",
        "//third_party/java/android_libs/guava_jdk5:base",
        "//third_party/java/android_libs/guava_jdk5:collect",
        "//third_party/java/androidx/annotation",
        "//third_party/java/error_prone:annotations",
    ],
)
