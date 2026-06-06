load("//java/com/google/devtools/staticanalysis/java/checker:build_defs.bzl", "android_library_with_nullness_check")
load("//tools/build_defs/android:rules.bzl", "android_local_test")

package(
    default_applicable_licenses = ["//third_party/beto_core:license"],
)

android_library_with_nullness_check(
    name = "test_common",
    testonly = True,
    srcs = ["TestData.java"],
    deps = ["//third_party/beto_core/nearby/presence/np_java_ffi"],
)

android_local_test(
    name = "ActionsTests",
    srcs = ["ActionsTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.ActionsTests",
    deps = [
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
    ],
)

android_local_test(
    name = "DecryptTests",
    srcs = ["DecryptTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.DecryptTests",
    deps = [
        ":test_common",
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
    ],
)

android_local_test(
    name = "DeserializeTests",
    srcs = ["DeserializeTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.DeserializeTests",
    deps = [
        ":test_common",
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
    ],
)

android_local_test(
    name = "OwnedHandleTests",
    srcs = ["OwnedHandleTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.OwnedHandleTests",
    deps = [
        "//third_party/beto_core/common/cooperative_cleaner",
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/mockito:mockito-android",
        "//third_party/java/truth:truth-android",
    ],
)

android_local_test(
    name = "SerializeTests",
    srcs = ["SerializeTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.SerializeTests",
    deps = [
        ":test_common",
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
    ],
)

android_local_test(
    name = "V1DataElementTests",
    srcs = ["V1DataElementTests.java"],
    jvm_flags = ["-Djava.library.path=third_party/beto_core/nearby/presence/np_java_ffi/k8"],
    test_class = "com.google.android.nearby.presence.rust.V1DataElementTests",
    deps = [
        "//third_party/beto_core/nearby/presence/np_java_ffi",
        "//third_party/java/junit:junit-android",
        "//third_party/java/truth:truth-android",
    ],
)
