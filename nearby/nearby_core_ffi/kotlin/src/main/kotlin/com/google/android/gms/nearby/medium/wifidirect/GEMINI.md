# Gemini Development Guidelines for CoreWifiDirect (Android Wi-Fi Direct FFI)

This document describes the `CoreWifiDirect.kt` class, which is the Android (Kotlin) implementation of the `WifiDirectFfi` interface defined in the Rust `wifi_direct` crate.

## 1. Overview

`CoreWifiDirect.kt` bridges the cross-platform Rust code in the `wifi_direct` module with Android's native Wi-Fi Direct capabilities. It uses the `WifiP2pManager` system service to handle Wi-Fi Direct group creation, connection, and management.

## 2. Role

*   Implements the `WifiDirectFfi` trait defined via UniFFI.
*   Provides the platform-specific logic to execute Wi-Fi Direct operations requested by the Rust layer.
*   Interacts heavily with `android.net.wifi.p2p.WifiP2pManager`.
*   Manages asynchronous operations using Kotlin coroutines, adapting Android's callback-based APIs.
*   Listens for system broadcasts related to Wi-Fi Direct state changes.

## 3. Key Components & Workflow

*   **`CoreWifiDirect` Class**: Implements `WifiDirectFfi` and also acts as a `BroadcastReceiver` for `WIFI_P2P_CONNECTION_CHANGED_ACTION`.

*   **Initialization (`initializeP2pChannel`)**: Obtains a `WifiP2pManager.Channel` instance, essential for all API calls. Registers the `BroadcastReceiver`.

*   **`createGroup(config: WifiDirectGroupConfigFfi)`**: Coroutine to create a new Wi-Fi Direct group.
    1.  Builds a `WifiP2pConfig` from the FFI configuration.
    2.  Calls `wifiP2pManager.createGroup()`, awaiting the result using `awaitActionListener`.
    3.  Waits for the connection state to become `CONNECTED` using `awaitConnectionStateChange`.
    4.  Fetches group details (SSID, passphrase, frequency, owner address) using `awaitGroupInfo` and `awaitConnectionInfo`.
    5.  Returns `WifiDirectGroupFfi` with the created group's details.

*   **`connectToGroup(ffiConfig: WifiDirectGroupFfi)`**: Coroutine to connect to an existing group.
    1.  Builds a `WifiP2pConfig`.
    2.  Calls `wifiP2pManager.connect()`, awaiting the result using `awaitActionListener`.
    3.  Waits for the connection state to become `CONNECTED` using `awaitConnectionStateChange`.

*   **Asynchronous Helpers**:
    *   `awaitActionListener`: Converts `ActionListener` callbacks into a `suspendCancellableCoroutine` with a timeout.
    *   `awaitConnectionStateChange`: Temporarily registers a `BroadcastReceiver` to suspend until a specific `NetworkInfo.DetailedState` is observed.
    *   `awaitGroupInfo`, `awaitConnectionInfo`: Wraps `requestGroupInfo` and `requestConnectionInfo` calls in `suspendCancellableCoroutine` with timeouts.

*   **Error Handling**: Uses custom `WifiDirectErrorFfi` exceptions to signal issues like invalid arguments, timeouts, or operational failures back to Rust.

## 4. Platform Dependencies

*   **Android SDK**: Uses `WifiP2pManager` APIs. Some features like setting group frequency require Android Q+ (`Build.VERSION_CODES.Q`).
*   **Permissions**: Requires Android permissions such as `ACCESS_FINE_LOCATION` (pre-T) and `NEARBY_WIFI_DEVICES` (T+).

## 5. Interaction with Rust

*   Rust code calls the `suspend` functions defined in `WifiDirectFfi` via the UniFFI bridge.
*   Kotlin coroutines manage the asynchronous nature of Android API calls and broadcast listeners.
*   Results and errors are returned to Rust using the FFI result types and custom error enums.
