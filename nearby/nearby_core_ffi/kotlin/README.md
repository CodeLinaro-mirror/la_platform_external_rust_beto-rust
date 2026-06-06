# Kotlin Library for Nearby Core

This directory contains the Kotlin bindings for the `nearby_core_ffi` Rust
crate, packaged as an Android Archive (AAR).

## Prerequisites

Before building, you must have the following installed:

- The Android SDK
- The Android NDK
- The `cargo-ndk` tool (`cargo install cargo-ndk`)
- The correct Rust target for Android (
  `rustup target add aarch64-linux-android`)

## How to Build

The build is managed by Gradle.

1. **Navigate to this directory:**
   ```bash
   cd kotlin
   ```

2. **Run the Gradle `assemble` task:**
   ```bash
   ./gradlew assemble
   ```

This command will perform all the necessary steps:

- Compile the Rust FFI crate for Android.
- Generate the Kotlin bindings using `uniffi_bindgen`.
- Compile the Kotlin code and package everything into AAR files.

### Environment Variables

The build script relies on the following environment variables being set:

- `ANDROID_HOME`: Should point to your Android SDK installation directory.
- `ANDROID_NDK_HOME`: Should point to your Android NDK installation directory.

If the build fails with an error indicating that the "SDK location not found",
you can alternatively create a file named `local.properties` in this directory (
`kotlin/`) with the following content:

```properties
sdk.dir=/path/to/your/android/sdk
```

Replace `/path/to/your/android/sdk` with the absolute path to your Android SDK
installation. However, setting the environment variables is the recommended
approach.

## Build Outputs

The final AAR files will be located in the `build/outputs/aar/` directory:

- `nearby-core-kotlin-debug.aar`
- `nearby-core-kotlin-release.aar`
