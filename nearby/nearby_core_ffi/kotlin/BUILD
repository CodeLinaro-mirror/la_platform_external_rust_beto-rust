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

load("//mobile/build:build_defs.bzl", "android_jni_library")
load("//tools/build_defs/android:rules.bzl", "android_binary", "android_instrumentation_test", "android_library")
load("//tools/build_defs/kotlin:rules.bzl", "kt_android_local_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
    default_visibility = ["//third_party/beto_core/nearby:__subpackages__"],
)

android_jni_library(
    name = "betocore_client_native",
    binary_name = "libbetocore.so",
    copts = select({
        "//tools/compilation_mode:opt": [
            "-fdata-sections",
            "-ffunction-sections",
            "-Oz",
        ],
        "//conditions:default": [],
    }),
    features = ["thin_lto"],  # Enables Link-Time Optimization
    lds = "betocore.lds",
    linkopts = select({
        "//tools/compilation_mode:opt": [
            "-Wl,-gc-sections",
            "-Wl,-s",
            "-Wl,--icf=all",
        ],
        "//conditions:default": [],
    }),
    visibility = ["//visibility:public"],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore",
    ],
)

android_library(
    name = "betocore_common",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/common/*.kt",
    ]),
    visibility = ["//visibility:public"],
    deps = [],
)

android_library(
    name = "betocore_core",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/core/*.kt",
    ]),
    visibility = ["//visibility:public"],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore_kotlin_android",
        "//third_party/java/android/android_sdk_linux/extras/android/compatibility/v4",
        "//third_party/java/androidx/appcompat",
        "//third_party/java/androidx/core/ktx",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)

android_library(
    name = "betocore_mediums",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/medium/**/*.kt",
    ]),
    visibility = ["//visibility:public"],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore_kotlin_android",
        "//third_party/java/android/android_sdk_linux/extras/android/compatibility/v4",
        "//third_party/java/androidx/appcompat",
        "//third_party/java/androidx/core/ktx",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)

android_library(
    name = "betocore_storage",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/storage/*.kt",
    ]),
    visibility = ["//visibility:public"],
    deps = [
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore_kotlin_android",
        "//third_party/java/android/android_sdk_linux/extras/android/compatibility/v4",
        "//third_party/java/androidx/appcompat",
        "//third_party/java/androidx/core/ktx",
    ],
)

# The betocore_client is the primary library for Nearby Core, providing a Kotlin API
# generated via UniFFI and managing native library initialization. When targeting
# Android, ensure betocore_client_native is included as a dependency to provide
# the necessary native binaries.
android_library(
    name = "betocore_client",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/betocore/*.kt",
    ]),
    proguard_specs = ["betocore_client_ffi.pro"],
    visibility = ["//visibility:public"],
    exports = [
        ":betocore_core",
        ":betocore_mediums",
        ":betocore_storage",
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore_kotlin_android",
    ],
    deps = [
        ":betocore_core",
        ":betocore_mediums",
        ":betocore_storage",
        "//logs/proto/wireless/beto/nearby:presence_client_log_java_proto_lite",
        "//third_party/beto_core/nearby/nearby_core_ffi:betocore_kotlin_android",
        "//third_party/java/android/android_sdk_linux/extras/android/compatibility/v4",
        "//third_party/java/androidx/appcompat",
        "//third_party/java/androidx/core/ktx",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)

android_library(
    name = "android_platform",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/medium/ble/Platform*.kt",
    ]),
    visibility = ["//visibility:public"],
)

android_library(
    name = "NearbyCoreTestLib",
    testonly = 1,
    srcs = ["src/androidTest/kotlin/com/google/android/gms/nearby/betocore/NearbyCoreTest.kt"],
    tags = ["manual"],
    deps = [
        ":betocore_client",
        ":betocore_client_native",
        "//third_party/android/androidx_test/core",
        "//third_party/android/androidx_test/ext/junit",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
        "//third_party/kotlin/mockito_kotlin:mockito_kotlin-android",
    ],
)

android_binary(
    name = "NearbyCoreTestApp",
    testonly = 1,
    manifest = "src/androidTest/AndroidManifest.xml",
    manifest_values = {
        "minSdkVersion": "21",
        "targetSdkVersion": "34",
    },
    deps = [
        ":NearbyCoreTestLib",
        "//third_party/android/androidx_test/runner/android_junit_runner",
    ],
)

android_instrumentation_test(
    name = "NearbyCoreTest",
    target_device = "//tools/mobile/devices/android/generic_phone:google_34_x86_64",
    test_app = ":NearbyCoreTestApp",
    test_class = "com.google.android.gms.nearby.betocore.NearbyCoreTest",
)

kt_android_local_test(
    name = "AndroidUdpSocketTest",
    srcs = ["src/test/kotlin/com/google/android/gms/nearby/core/AndroidUdpSocketTest.kt"],
    manifest = "src/androidTest/AndroidManifest.xml",
    test_class = "com.google.android.gms.nearby.core.AndroidUdpSocketTest",
    deps = [
        ":betocore_core",
        "//third_party/android/androidx_test/core",
        "//third_party/android/androidx_test/ext/junit",
        "//third_party/java/truth:truth-android",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines_test-jvm",
    ],
)

android_library(
    name = "quickshare_mediums",
    srcs = glob([
        "src/main/kotlin/com/google/android/gms/nearby/medium/ble/**/*.kt",
    ]),
    visibility = ["//visibility:public"],
    deps = [
        "//third_party/beto_core/nearby/sharing/quick_share_ffi/kotlin:quickshare_kotlin_android",
        "//third_party/java/android/android_sdk_linux/extras/android/compatibility/v4",
        "//third_party/java/androidx/appcompat",
        "//third_party/java/androidx/core/ktx",
        "//third_party/kotlin/kotlinx_coroutines:kotlinx_coroutines-android",
    ],
)
