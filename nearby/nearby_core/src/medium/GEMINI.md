# Gemini Development Guidelines for `nearby_core::medium`

This document outlines the structure and key components of the `medium` module within the `nearby_core` crate.

## 1. Overview

The `medium` module is responsible for abstracting and managing all physical communication mediums used for Nearby Connections and Presence. It provides a unified interface for operations like broadcasting, scanning, and establishing connections, regardless of the underlying technology (BLE, Wi-Fi, mDNS, etc.).

## 2. Core Components

*   **`medium.rs`**: Defines the primary traits, enums, and data structures for the medium layer.
    *   **`MediumManager` Trait**: The central interface for all medium operations. Key methods include `update_broadcast`, `update_scan`, `try_connect`, `incoming_connection`, `update_connection_server`, and methods for adhoc Wi-Fi management.
    *   **Enums**: Defines types like `BroadcastMedium`, `ScanMedium`, `ConnectionInfo`, `ConnectionServerType`, `ConnectionMedium`, and `MediumError`.
    *   **Structs**: Defines data structures like `BroadcastMediumRequest`, `ScanResult`, `PendingConnectionResult`, and the `PhysicalSocket` trait for an active connection.

*   **`manager.rs` (`medium::manager`)**: Contains the concrete implementation of the `MediumManager` trait, named `MediumManagerImpl`.
    *   **State Management**: `MediumManagerImpl` delegates medium-specific logic to internal state managers:
        *   `BroadcastState`: Handles broadcasting logic for various mediums.
        *   `ScanState`: Handles scanning logic for various mediums.
        *   `ConnectionState`: Manages outgoing connection attempts.
        *   `ServerState`: Manages incoming connection listeners/servers.
    *   **Platform APIs**: It utilizes platform-specific APIs injected at creation time (e.g., `BleApi`, `MdnsApi`, `WifiDirectMedium`, `NetworkApi`).
    *   **Submodules**: Organizes implementation details into `broadcast.rs`, `scan.rs`, `connection.rs`, `server.rs`, `sockets.rs`, and `wifi.rs`.

*   **`utils.rs`**: Contains utility functions used within the medium module.

## 3. Key Concepts

*   **Abstraction**: The `MediumManager` trait hides the complexity of individual medium APIs.
*   **Delegation**: `MediumManagerImpl` delegates tasks to specialized sub-components (`BroadcastState`, `ScanState`, etc.).
*   **Asynchronous Operations**: Most medium operations are asynchronous, utilizing `async/await`.
*   **TCP Connections**: The `ConnectionInfo` enum includes a `Tcp` variant, and `medium::manager::connection` handles TCP connection setup via `try_tcp_connect`.

## 4. Network and Connection Management

This section details the implementation of connection-oriented operations and network state tracking.

### `connect`
*   **Purpose**: Initiates a direct connection to a remote device using a specified medium (e.g., BLE L2CAP).
*   **Implementation**:
    *   Delegates primarily to `ConnectionState` or handles specific mediums directly within `MediumManagerImpl`.
    *   For BLE L2CAP, it utilizes `ble_api.connect_to_ble_l2cap_server` via a blocking helper `run_blocking_cancelable` to ensure the operation can be aborted by the caller.
    *   Returns a `PhysicalSocket` upon success.

### `host_network` & `join_network`
*   **Purpose**: Manages the lifecycle of adhoc networks (e.g., Wi-Fi Direct, IP over BLE L2CAP).
*   **Ownership**: Returns an `Arc<Box<dyn Network>>`. This shared ownership is critical because the `MediumManager` retains a reference to the network to track its "Open" state and notify subscribers.
*   **State Tracking**:
    *   When a network is successfully hosted or joined, it is added to an internal `active_networks` map in `MediumManagerImpl`.
    *   A `watch::Sender<bool>` is created for each network to signal its liveness.
    *   The new network is broadcast to all active subscribers of `broadcasting_networks`.

### `broadcasting_networks`
*   **Purpose**: Allows consumers to observe the set of currently active networks.
*   **Behavior (Snapshot + Updates)**:
    *   **Snapshot**: Immediately upon subscription, the caller receives `BroadcastingNetwork` handles for all currently active networks.
    *   **Live Updates**: The subscriber continues to receive handles for any *new* networks created via `host_network` or `join_network`.
*   **Liveness**: Each `BroadcastingNetwork` handle contains a `broadcast_state: watch::Receiver<bool>`. Consumers watch this channel to detect when a specific network is closed or no longer broadcasting.

### `active_server_sockets`
*   **Purpose**: Allows consumers to observe the set of currently open server sockets (e.g., listening ports).
*   **Implementation**: Delegates to `ServerState`.
*   **Behavior (Snapshot + Updates)**:
    *   `ServerState` aggregates snapshots from all its sub-states (`L2capServerState`, `TcpServerState`, etc.).
    *   The subscriber receives `IncomingConnectionListener` handles for all existing open ports immediately.
    *   Subsequent calls to `update_connection_server` that open new ports will notify the subscriber.
*   **Liveness**: Similar to networks, each `IncomingConnectionListener` handle contains an `active_state: watch::Receiver<bool>` that signals when that specific server socket is closed.

## 5. How to Extend

To add support for a new medium:

1.  Update enums in `medium.rs` (e.g., `BroadcastMedium`, `ConnectionInfo`).
2.  Inject the new medium's platform API into `MediumManagerImpl`.
3.  Modify the relevant state managers (e.g., `BroadcastState`, `ScanState`) to use the new API.
4.  Implement any necessary logic within the submodules in `medium::manager`.
