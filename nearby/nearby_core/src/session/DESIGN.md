# Session Manager Architecture and Flows

This document summarizes the architecture of the session management layer in `nearby_core` and the typical flows for establishing small message and high bandwidth sessions.

## Architecture: Interaction Between Layers

The `session` module is responsible for orchestrating the connection lifecycle between the local device and remote devices. It manages three key components:

1.  **Session Manager (`SessionManagerImpl`)**: The top-level orchestrator. It manages a collection of active `DeviceSession` objects (one for each unique remote device). It provides the public API to create small-message and high-bandwidth sessions.
2.  **Device Session (`DeviceSession`)**: A coordinator for a specific peer device. It holds the active L2 Data Link and the L4 Transport clients/servers. It observes link status changes and updates the transport accordingly.
3.  **Data Link Layer (`data_link::DeviceDataLink`)**: Represents the L2 physical connection (e.g., BLE, Wi-Fi Direct, Wi-Fi Aware). It handles physical medium connectivity, connection constraints evaluation, and executes medium migrations.
4.  **Transport Layer (`transport::ClientPeerTransport` / `ServerPeerTransport`)**: Represents the L4 logical channel. It manages logical protocols (HTTP/3, CoAP), handles session authentication (TLS/handshake, PIN comparisons), and can swap its underlying physical socket dynamically when the Data Link layer migrates the medium.

### Event-Driven Interaction
- **Constraint Requests**: The `SessionManager` sets `ConnectionConstraints` (e.g., `LowBandwidth`, `HighBandwidth`) on the `DeviceSession`. The `DeviceSession` aggregates these constraints and forwards them to the `DataLink`.
- **Physical Socket Creation/Migration**: When the `DataLink` establishes a new physical socket (or upgrades an existing one via migration), it emits a `ClientSideLinkResult`.
- **Transport Upgrade**: A background monitor in `DeviceSession` catches this `ClientSideLinkResult` and passes the new socket to the `ClientPeerTransport` via `update_with_new_socket()`. The transport seamlessly transitions to using the new medium.

---

## Flow: Creating a Small Message Session

A small message session is optimized for short, quick data transfers (e.g., over BLE) and generally uses the `LowBandwidth` constraint.

1.  **Request Initiation**: The caller invokes `create_small_message_session`. The session manager prepares constraints as `ConnectionConstraints::LowBandwidth`.
2.  **Bootstrap Check**: The `SessionManager` looks up the corresponding `DeviceSession`. It checks if the `ClientPeerTransport` already has an active connection.
3.  **Physical Bootstrap**: If there is no active connection, the `SessionManager` triggers a bootstrap connection update (`is_bootstrap = true`). The `DeviceSession` requests the `DataLink` to establish a `LowBandwidth` link.
4.  **Socket Delivery**: The `DataLink` connects (e.g., via BLE), and delivers the new socket to the `Transport` layer.
5.  **Authentication**: `SessionManager` calls `create_and_authenticate_client_session` on the transport. The transport performs the TLS handshake and necessary protocol-level authentication over the low-bandwidth link.
6.  **Constraint Finalization**: After authentication, the `SessionManager` triggers a final connection update (`is_bootstrap = false`) with `LowBandwidth`. Since the physical link already meets this constraint, the `DataLink` immediately resolves it.
7.  **Completion**: The `SmallMessageClientSessionImpl` is returned to the caller.

---

## Flow: Creating a High Bandwidth Session

A high bandwidth session is intended for heavy payloads (e.g., file transfers) and requires medium migration (e.g., BLE to Wi-Fi Direct). It follows a "bootstrap -> authenticate -> upgrade" sequence.

1.  **Request Initiation**: The caller invokes `create_high_bandwidth_session`. The requested constraint is `ConnectionConstraints::HighBandwidth`.
2.  **Physical Bootstrap (Low Bandwidth)**: 
    - The `SessionManager` checks the `DeviceSession` for an active transport. 
    - If none exists, it triggers a bootstrap connection update (`is_bootstrap = true`).
    - **Crucially**, during bootstrap, the `DeviceSession` overrides the `HighBandwidth` requirement and initially forces a `ConnectionConstraints::LowBandwidth` request to the `DataLink`. This establishes a reliable, low-power baseline connection (e.g., BLE) capable of carrying control signals.
3.  **Authentication**: Over this newly established low-bandwidth socket, the `Transport` executes `create_and_authenticate_client_session` to perform the handshake and authenticate the peer securely.
4.  **Data Link Upgrade (High Bandwidth)**:
    - Once authenticated, the `SessionManager` triggers a steady-state connection update (`is_bootstrap = false`) with the true `HighBandwidth` constraint.
    - The `DeviceSession` aggregates active constraints and issues a `HighBandwidth` request to the `DataLink`.
    - The `DataLink` evaluates its current medium, sees it lacks high bandwidth, and initiates a medium migration (e.g., `request_adhoc_wifi` via the `MediumMigrationInitiator`).
5.  **Transport Migration**:
    - The devices negotiate and establish the Wi-Fi Direct/Aware link.
    - The `DataLink` emits the new high-bandwidth socket via `ClientSideLinkResult`.
    - The `DeviceSession` monitor receives the new socket and calls `transport.update_with_new_socket()`. The HTTP/3 transport connection seamlessly migrates to the new high-bandwidth socket.
6.  **Completion**: The `HighBandwidthClientSessionImpl` is returned to the caller, fully authenticated and running over a high-bandwidth channel.
