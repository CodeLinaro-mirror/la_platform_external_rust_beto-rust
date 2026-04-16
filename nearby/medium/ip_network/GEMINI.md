# Gemini Development Guidelines for `ip_network`

This document outlines the structure and key components of the `ip_network` crate.

## 1. Overview

The `ip_network` crate provides a cross-platform API for IP-based network communication. Its primary goal is to abstract platform-specific networking details, offering a consistent interface for establishing and managing network connections.

Currently, the implementation is focused on **Android** and supports **IPv6 over Bluetooth L2CAP**.

## 2. Core Components

*   **`src/lib.rs`**:
    *   The main entry point of the crate.
    *   Exports the `get()` function, which returns a platform-specific implementation of the `NetworkApi` trait.
    *   Currently, it only supports Android.

*   **`src/api.rs`**:
    *   Defines the core public API traits and data structures.
    *   **`NetworkApi` Trait**: The main interface for requesting network connections. The key method is `request_network`.
    *   **`NetworkHandle` Trait**: Represents an active network request. It allows subscribing to state changes (`state()`), getting network capabilities and information, binding sockets (`bind_socket()`), and stopping the request (`stop()`).
    *   **Data Structures**: Includes enums and structs like `NetworkState`, `NetworkTransport`, `BluetoothOptions` (for L2CAP Server/Client), `NetworkRequest`, `NetworkInfo`, `NetworkCapabilities`, and error types (`NetworkError`, `NetworkLibError`).

*   **`src/platform/android.rs`**:
    *   Contains `AndroidNetwork`, the Android-specific implementation of `NetworkApi`.
    *   Interacts with the Android platform layer (likely Kotlin/Java) through a UniFFI bridge.
    *   Uses a `NetworkFfi` trait instance provided via the `setup_network()` function.
    *   `NetworkHandleImpl` implements `NetworkHandle` by receiving events from the FFI layer.

*   **`src/platform/android/ffi.rs`**:
    *   Defines the UniFFI interface (`uniffi::include_scaffolding!`).
    *   Specifies the `NetworkFfi` trait, which must be implemented on the Android side to handle network requests.
    *   Specifies the `NetworkEventReceiverFfi` trait for the Android side to send network events back to Rust.
    *   Contains FFI-compatible structs mirroring those in `api.rs`.

## 3. Workflow

1.  **Initialization**: The Android platform code calls `setup_network()` to provide the Rust side with an implementation of `NetworkFfi`.
2.  **Requesting Network**: A user of this crate calls `ip_network::get()` to get the `AndroidNetwork` instance and then calls `request_network()` with a `NetworkRequest` (e.g., configured for Bluetooth L2CAP).
3.  **FFI Call**: `AndroidNetwork` converts the request to FFI types and calls the Android implementation through the `NetworkFfi` interface.
4.  **Event Handling**: The Android side performs the network operations and sends events (e.g., network available, lost) back to Rust via the `NetworkEventReceiverFfi`.
5.  **State Updates**: `NetworkHandleImpl` listens for these events and updates the `NetworkState`, which can be observed through the `state()` method.

## 4. Key Concepts

*   **UniFFI**: Used to bridge Rust and Kotlin/Java for the Android implementation.
*   **FFI Abstraction**: The `NetworkFfi` and `NetworkEventReceiverFfi` traits define the contract between the Rust core logic and the platform-specific (Android) implementation.
*   **Asynchronous Operations**: Network operations and event handling are asynchronous.
*   **IPv6 over L2CAP**: The current primary use case, enabling IP communication over Bluetooth.
