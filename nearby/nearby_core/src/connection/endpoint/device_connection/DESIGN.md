# Device Connection Design

## Overview

The `DeviceConnection` layer is responsible for managing multiplexed communication with a single remote device. It abstracts the underlying physical links (Outgoing and Incoming) and provides a virtualized "endpoint" interface to higher-level discovery protocols.

## Key Components

### 1. `DeviceConnection` Trait
The primary interface for the `channel_manager`. It allows:
- Adding virtual endpoints (`add_endpoint`, `add_incoming_endpoint`).
- Updating connection constraints (bandwidth, topology).
- Monitoring the collective status of all endpoints on a device.

### 2. `DeviceConnectionImpl<ODL, IDL>`
The central coordinator that manages the mapping between higher-level virtual endpoints and low-level physical links.
- **Generics**: Parameterized by `OutgoingDeviceLink` and `IncomingDeviceLink` to support different medium implementations.
- **Internal State**: Uses `DeviceConnectionInner` protected by an `AsyncMutex` to track active/pending endpoints and link states.

### 3. Physical Links
- **`OutgoingDeviceLink`**: Manages the lifecycle of an outbound physical connection (e.g., BLE, WiFi).
- **`IncomingDeviceLink`**: Manages the lifecycle of an inbound connection accepted via a server.

## Multiplexing & Lifecycle

### Endpoint Management
- **Outgoing Path**: Endpoints start as `Pending`. Once the physical link reaches `PhysicalLinkEstablished` or `Connected`, the manager performs the service-level handshake and moves them to `Connected`.
- **Incoming Path**: Endpoints are added once a physical link is already established and a service-level request is received.

### Constraint Aggregation
The layer aggregates constraints from all active endpoints to determine the required state of the physical link:
- **Bandwidth**: If any endpoint requires `HighBandwidth`, the link attempts an upgrade.
- **Mobility/IP**: Logical OR of all endpoint requirements.
- **Topology**: Uses the `max()` of all requested topology constraints.

### Link State Mapping (Outgoing)
The internal state of the physical link is mapped to a public `OutgoingDeviceLinkState`:
- `None` & `Connecting` -> `OutgoingDeviceLinkState::None`: No working channel established yet.
- `PhysicalLinkEstablished` -> `OutgoingDeviceLinkState::PhysicalLinkEstablished`: Physical channel ready for handshake.
- `Connected` & `Migrating` -> `OutgoingDeviceLinkState::Connected`: Signaling channel bound, ready for upgrades.
- `Failed` -> `OutgoingDeviceLinkState::Failed`: Terminal failure state.

### Best Effort Flag
The `OutgoingDeviceLinkState::Connected` state includes a `best_effort: bool` flag.
- When `true`, it indicates that the link has already attempted to satisfy all current aggregated constraints (e.g., attempted a high-bandwidth upgrade) but failed.
- The `DeviceConnection` layer uses this flag to decide whether to fail new endpoint requests that require constraints that cannot be met, rather than repeatedly attempting failing upgrades.

## Failure & Monitoring

### Monitoring Tasks
Each active endpoint is monitored by two background tasks:
1. **`on_closed`**: Monitors the `ServiceConnection` for explicit closure (local or remote).
2. **Medium Failure**: Monitors the `SignalingChannel` for physical link drops.

### Passive Recovery (Incoming Links)
Due to the lack of medium-level failure indicators for some incoming transports (e.g., L2CAP/UDP), incoming links implement a **20-second passive wait**.
- When a `MediumFailed` status is detected, the manager waits 20 seconds for a potential `Connected` recovery before notifying higher layers of closure.

### Cancellation
Pending endpoints can be cancelled via their `cancellation_token`. The manager ensures that cancellation tasks are aborted and resources (like constraints) are cleaned up correctly if the endpoint is removed or upgraded.
