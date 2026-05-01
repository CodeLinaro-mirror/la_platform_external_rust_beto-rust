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

load("//third_party/bazel_rules/rules_cc/cc:cc_binary.bzl", "cc_binary")
load("//third_party/bazel_rules/rules_cc/cc:cc_library.bzl", "cc_library")
load("//third_party/bazel_rules/rules_cc/cc:cc_test.bzl", "cc_test")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

cc_library(
    name = "np_cpp_ffi",
    srcs = [
        "nearby_protocol.cc",
    ],
    hdrs = [
        "include/nearby_protocol.h",
    ],
    compatible_with = ["//buildenv/target:non_prod"],
    copts = ["-Wno-ctad-maybe-unsupported"],
    visibility = ["//third_party/nearby/presence:__subpackages__"],
    deps = [
        "//devtools/rust:rust_okay_here",
        "//third_party/absl/status",
        "//third_party/absl/status:statusor",
        "//third_party/absl/strings",
        "//third_party/absl/strings:str_format",
        "//third_party/beto_core/nearby/presence/np_c_ffi",
    ],
)

cc_binary(
    name = "np_cpp_sample",
    srcs = [
        "sample/main.cc",
    ],
    deps = [
        ":np_cpp_ffi",
        "//devtools/rust:rust_okay_here",
        "//third_party/absl/strings",
        "//third_party/beto_core/nearby/presence/np_c_ffi:np_c_ffi_types",
    ],
)

cc_test(
    name = "np_cpp_ffi_test",
    size = "small",
    srcs = glob(include = [
        "tests/*.cc",
        "tests/*.h",
    ]),
    deps = [
        ":np_cpp_ffi",
        ":shared_util",
        "//devtools/rust:rust_okay_here",
        "//testing/base/public:gunit_main_no_googleheapcheck",
        "//third_party/absl/status",
        "//third_party/absl/status:statusor",
        "//third_party/absl/strings",
        "//third_party/absl/strings:str_format",
        "//third_party/beto_core/nearby/presence/np_c_ffi",
    ],
)

cc_library(
    name = "shared_util",
    srcs = [
        "shared/shared_test_util.cc",
        "shared/shared_test_util.h",
    ],
    hdrs = [
        "shared/shared_test_util.h",
    ],
    compatible_with = ["//buildenv/target:non_prod"],
    deps = [
        ":np_cpp_ffi",
        "//devtools/rust:rust_okay_here",
    ],
)

cc_test(
    name = "np_cpp_fuzzers",
    srcs = ["fuzz/deserialization_fuzzer.cc"],
    tags = ["noautofuzz"],
    deps = [
        ":np_cpp_ffi",
        ":shared_util",
        "//testing/base/public:gunit_main",
        "//testing/fuzzing:fuzztest",
        "//third_party/beto_core/nearby/presence/np_c_ffi:np_c_ffi_types",
    ],
)
