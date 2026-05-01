# BeTo Core FFI for iOS (iOS) and Kotlin (Android)

This crate uses UNIFFI to implement async APIs in iOS and Kotlin.

## iOS FFI Generation

This crate relies on `uniffi_bindgen` to generate iOS bindings and other relevant files. To generate the xcframework that can be used in Xcode, you will need to install and run `cargo-ios`.

### Install cargo-ios

To install `cargo-ios`, you will need to first clone the cargo-ios repository [here](https://github.com/anayw2001/cargo-ios/tree/main).

Once cloned, run the following command:
```
cargo install --path <path to cloned cargo-ios>
```

### Run cargo ios

To generate the XCFramework artifact, run the following command:

```
cargo ios package --xcframework-name betocoreFFI -y --name BetoCoreFfi
```

This will generate an XCFramework archive compatible with macOS, iOS, and the iOS simulator.

## Kotlin FFI Generation

Generating the Kotlin bindings is a two-step process. First, you need to compile the crate using `cargo-ndk`, and then you can generate the bindings using `uniffi_bindgen`.

### 1. Install cargo-ndk

If you don't have `cargo-ndk` installed, you can install it by running:
```
cargo install cargo-ndk
```

### 2. Compile the crate for Android

Next, compile the crate for the `arm64-v8a` architecture, which is a common Android architecture:
```
cargo ndk -t arm64-v8a build
```

### 3. Generate the Kotlin bindings

Finally, generate the Kotlin bindings using `uniffi_bindgen`. This command points to the compiled library from the previous step and specifies Kotlin as the output language.

```
cargo run -p uniffi_bindgen generate --library ../target/aarch64-linux-android/debug/libbetocore.so --language kotlin --out-dir kotlin/src/main/kotlin
```
