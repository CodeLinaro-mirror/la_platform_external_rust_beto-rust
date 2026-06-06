load("//java/com/google/devtools/staticanalysis/java/checker:build_defs.bzl", "android_library_with_nullness_check")
load("//tools/build_defs/android:rules.bzl", "android_binary")

package(default_applicable_licenses = ["//third_party/beto_core:license"])

default_manifest_values = {
    "debuggable": "true",
    "package": "com.google.nearby.ldttestapp",
}

android_binary(
    name = "app",
    testonly = 1,
    custom_package = "com.google.nearby.ldttestapp",
    manifest = "AndroidManifest.xml",
    manifest_values = default_manifest_values,
    tags = [
        "nobuilder",
        "notap",
    ],
    deps = [
        ":app_lib",
    ],
)

android_library_with_nullness_check(
    name = "app_lib",
    testonly = 1,
    srcs = ["src/com/google/nearby/ldttestapp/MainActivity.kt"],
    custom_package = "com.google.nearby.ldttestapp",
    manifest = "AndroidManifest.xml",
    resource_files = glob(["res/**/*"]),
    tags = [
        "nobuilder",
        "notap",
    ],
    deps = [
        "//third_party/beto_core/nearby/presence/ldt_np_jni:ldt_np_jni_java",
    ],
)
