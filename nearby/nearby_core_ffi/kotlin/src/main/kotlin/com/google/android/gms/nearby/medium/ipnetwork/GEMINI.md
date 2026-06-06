# Gemini Development Guidelines for CoreNetwork (Android IP Network FFI)

This document describes the `CoreNetwork.kt` class, which is the Android (Kotlin) implementation of the `NetworkFfi` interface defined in the Rust `ip_network` crate.

## 1. Overview

`CoreNetwork.kt` acts as the bridge between the cross-platform Rust code in `ip_network` and the Android operating system's networking capabilities, primarily using the `ConnectivityManager` framework. It enables Nearby to establish and manage IP networks, with a focus on IPv6 over Bluetooth L2CAP.

## 2. Role

*   Implements the `NetworkFfi` trait defined via UniFFI in the `ip_network` Rust crate.
*   Handles requests from the Rust layer to create network connections (e.g., L2CAP server or client).
*   Uses Android's `ConnectivityManager`, `NetworkRequest`, `NetworkCallback`, and `L2capNetworkSpecifier` APIs.
*   Manages the lifecycle of network requests and their states.
*   Provides an event stream back to the Rust layer through the `NetworkEventReceiverFfi` interface.
*   Enables binding sockets to the specific network to direct traffic.

## 3. Key Components & Workflow

*   **`CoreNetwork` Class**: The main class implementing `NetworkFfi`.
    *   `requestNetwork(request: NetworkRequestFfi)`: Entry point from Rust. Dispatches to server or client L2CAP request methods based on the request type.

*   **L2CAP Server (`requestL2capServerNetwork`)**:
    1.  Uses `L2capNetworkSpecifier` with `ROLE_SERVER`.
    2.  Calls `connectivityManager.reserveNetwork()` to pre-allocate a PSM for incoming connections.
    3.  `onReserved()` callback receives the PSM, sent back to Rust as initial capabilities.
    4.  `onAvailable()` callback is triggered when a client connects.

*   **L2CAP Client (`requestL2capClientNetwork`)**:
    1.  Uses `L2capNetworkSpecifier` with `ROLE_CLIENT`, target device address, and PSM.
    2.  Calls `connectivityManager.requestNetwork()` to connect to the server.
    3.  `onAvailable()` callback is triggered when the connection is established.

*   **`CoreNetworkEventReceiver` Class**: Implements `NetworkEventReceiverFfi` to send events back to Rust.
    *   Uses a Kotlin `Channel` to queue events (`NetworkEventFfi`).
    *   The `event()` suspend function allows Rust to await network events.
    *   `bindSocket(fd: Int)`: Crucially, uses `Network.bindSocket()` to associate a file descriptor with the L2CAP network, ensuring data flows over the Bluetooth link.
    *   `stop()`: Cleans up the Android-side network request and resources.

*   **State Management**: `NetworkSession` data class holds the state (`UNAVAILABLE`, `WAITING_FOR_NETWORK`, `RESERVED`, `AVAILABLE`), `NetworkCallback`, and `Network` object for each request, managed in a `ConcurrentHashMap`.

## 4. Platform Dependencies

*   **Android SDK**: Requires `Build.VERSION_CODES.UPSIDE_DOWN_CAKE` (API 34+) for L2CAP network specifier features.
*   **`ConnectivityManager`**: The core Android framework class used to interact with networks.

## 5. Interaction with Rust

*   The Rust `ip_network` crate calls methods on `CoreNetwork` via the UniFFI bridge.
*   `CoreNetwork` sends events back to Rust by invoking methods on the `NetworkEventReceiverFfi` instance, which are implemented as suspending functions on the Rust side, effectively bridging Kotlin coroutines and Rust async.
