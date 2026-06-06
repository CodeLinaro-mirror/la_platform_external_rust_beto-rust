# Gemini Development Guidelines for `wifi_direct` (Rust Crate)

This document outlines the structure and key components of the `wifi_direct` Rust crate, which provides the Rust-side interface for Wi-Fi Direct operations, primarily interacting with an Android implementation via UniFFI.

## 1. Overview

The `wifi_direct` crate defines a platform-agnostic `WifiDirectMedium` trait for Wi-Fi Direct group operations. The current primary implementation targets Android, bridging to Kotlin code using UniFFI.

## 2. Core Components

*   **`src/lib.rs`**: The main crate entry point.
    *   **`WifiDirectMedium` Trait**: Defines the core asynchronous interface for Wi-Fi Direct operations:
        *   `create_group(...) -> Result<WifiDirectGroup, WifiDirectError>`
        *   `connect_to_group(...) -> Result<(), WifiDirectError>`
        *   `remove_group(...) -> Result<(), WifiDirectError>`
    *   **`WifiDirectGroupConfig`**: Struct for configuring a new group (SSID, passphrase, channel).
    *   **`WifiDirectGroup`**: Struct representing an active group (SSID, passphrase, frequency, owner IP).
    *   **`WifiDirectError`**: Enum for crate-specific errors.
    *   **`get()`**: Platform-conditional function to retrieve an instance of `Arc<AsyncMutex<dyn WifiDirectMedium>>`. Only implemented for Android.

*   **`src/platform/android.rs`**: Contains the Android-specific UniFFI bridge implementation.
    *   **`WIFI_DIRECT` Static**: A `OnceLock` holding the `WifiDirectManager` instance, initialized by the Kotlin side.
    *   **`setup_wifi_direct()`**: An `uniffi::export` function called from Kotlin to inject the `WifiDirectFfi` implementation.
    *   **`WifiDirectManager`**: Implements the `WifiDirectMedium` trait. It wraps an `Arc<dyn WifiDirectFfi>` instance.
    *   **Method Implementation**: Methods like `create_group` convert Rust types to FFI types, call the async methods on the `self.ffi` (Kotlin implementation), handle `CancellationToken`, and convert results/errors back from FFI types.

*   **`src/platform/android/ffi.rs`**: Defines the UniFFI interface.
    *   **`WifiDirectFfi` Trait**: An `uniffi::export(with_foreign)` trait with `async fn` members (`create_group`, `connect_to_group`, `cancel_connect`, `remove_group`). This trait must be implemented in the Kotlin code (`CoreWifiDirect.kt`).
    *   **FFI Data Structures**: `uniffi::Record` structs (`WifiDirectGroupConfigFfi`, `WifiDirectGroupFfi`) and a `uniffi::Error` enum (`WifiDirectErrorFfi`) for data exchange across the FFI boundary.
    *   **Type Conversions**: `impl From/TryFrom` are provided to convert between the crate's types and the FFI types.

## 3. Workflow

1.  **Initialization**: The Android Kotlin code calls the exported `setup_wifi_direct()` function, providing its implementation of the `WifiDirectFfi` trait.
2.  **Usage**: Other Rust crates (e.g., `nearby_core`) call `wifi_direct::get()` to obtain the `WifiDirectMedium` instance.
3.  **FFI Call**: When methods like `create_group` are called on the Rust side, `WifiDirectManager` delegates the call to the wrapped Kotlin implementation through the `WifiDirectFfi` trait, handling type conversions and cancellation.
4.  **Results**: The Kotlin implementation (asynchronously) returns results or errors, which are converted back to Rust types by `WifiDirectManager`.

## 4. Key Concepts

*   **UniFFI**: Facilitates the connection between Rust and Kotlin.
*   **Trait-based Abstraction**: `WifiDirectMedium` provides a clear interface for Wi-Fi Direct logic.
*   **FFI Wrapping**: `WifiDirectManager` wraps the FFI calls, adding cancellation support and type safety.
*   **Platform-Specific Implementation**: The actual Wi-Fi Direct logic resides in the Kotlin code, accessed via the `WifiDirectFfi` trait.
