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

load("//third_party/protobuf/bazel:proto_library.bzl", "proto_library")
load("//third_party/protobuf/rust:defs.bzl", "rust_proto_library")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
)

proto_library(
    name = "credential_proto",
    srcs = [
        "broadcast_credential.proto",
        "credential.proto",
        "credential_book.proto",
        "metadata.proto",
        "saved_device_record.proto",
    ],
    strip_import_prefix = "/third_party/beto_core/nearby/identity/credential_proto/proto",
)

rust_proto_library(
    name = "credential_rust_proto",
    visibility = [
        "//third_party/beto_core:__subpackages__",
    ],
    deps = [
        ":credential_proto",
    ],
)
