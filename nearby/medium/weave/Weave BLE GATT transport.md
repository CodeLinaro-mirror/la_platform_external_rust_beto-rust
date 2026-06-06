# Weave BLE GATT transport

**[go/weave-ble-gatt-transport](https://goto.google.com/weave-ble-gatt-transport)**

*Oct 2015 - arnarb@*

**Status**: Adopted and implemented as of late 2016 onwards. Used in production outside Weave (which is cancelled) by Nearby, ProximityAuth, and other products.

**Contributors (In no particular order):** mfucci@, ederle@, bozhu@, gene@, jasonlong@, vikgup@, jmccullough@, mcolagrosso@, msarda@, Andrew Stebbins and others at Nest.

## Table of Contents

- [Assumptions and design rationale](#assumptions-and-design-rationale)
  - [Throughput vs. reliability](#throughput-vs-reliability)
  - [Flexible MTU sizes](#flexible-mtu-sizes)
  - [Flow control](#flow-control)
  - [Error detection and handling](#error-detection-and-handling)
  - [Using GATT long writes](#using-gatt-long-writes)
- [Base UUID](#base-uuid)
- [Service UUID](#service-uuid)
- [Characteristics](#characteristics)
- [Socket](#socket)
  - [Control packets](#control-packets)
  - [Data packets](#data-packets)
  - [Connection establishment](#connection-establishment)
  - [Data transmission](#data-transmission)
  - [Connection teardown](#connection-teardown)

## Assumptions and design rationale

### Throughput vs. reliability

GATT provides two types of write operations to characteristics:
- **Write requests:** to which a server must reply with a confirmation that the value was received and written.
- **Write commands:** which do not have a confirmation.

Similarly, a GATT server can send data to a client either through:
- **Indications:** which the client must confirm.
- **Notifications:** which are unconfirmed.

In order to simplify this protocol, reliable packet delivery is guaranteed by using write requests and indications of the underlying stack.

On a Bluetooth LE connection, data is exchanged during fixed time intervals, referred to as a *connection interval*. The length of a connection interval is fixed for a particular connection, and symmetric, and ranges from 7.5ms to 4s. Only one write request or notification can be sent during a connection interval, and the following connection interval is needed to deliver the acknowledgement.

Data is also exchanged in transmission units limited in size to the connection MTU. While the MTU is adjustable, the minimum and only value devices are required to support is 23 bytes. The BLE stack uses 3 of those bytes for a header, so usable space in each transmission unit is in many cases only 20 bytes. That means that confirmed writes and indications can achieve a maximum data rate of 20 bytes every 15 ms, which amounts to 1.33 kBps.

Since Weave messages are generally small this protocol chooses to use reliable writes and indications despite the limited speed. This requires less error checking and handling in the protocol itself, thereby simplifying it. Future versions may add control messages to enable faster transfers.

### Flexible MTU sizes

Some BLE devices are able to negotiate a larger MTU. This protocol defines connection setup messages where the underlying MTU is recorded, as well as how to break large messages into packets that fit in the transmission units. In order to decrease overhead, the protocol supports larger MTU values when available.

### Flow control

In a fully generic socket protocol for embedded devices, a sender should take care not to transmit more data than the receiver has buffers for. This design does not provide such flow control messages, and instead defers this to the applications built on this protocol. In the case of Weave, this can be achieved by the following requirements on the application layers:

1.  A Weave client acts as the GATT client, and a Weave server acts as the GATT server.
2.  The Weave client does not issue more than *N* requests to a server than it can handle simultaneously. This implies that an application protocol must either negotiate the number *N* of simultaneous requests, or fix it by definition.
3.  The Weave server provides enough buffer space to receive *N* Weave request each of maximum size (currently 512 bytes), plus any overhead incurred by this protocol and by the encryption layer.
4.  The Weave client maintains enough buffer space to at any time receive status updates (through GATT indications) as the particular application demands.

### Error detection and handling

Despite confirmed writes and indications, packets may be dropped, duplicated or reordered in rare cases, e.g. due to bugs in underlying BT stacks. A remote peer may also become unresponsive without the local BLE stack reporting that the connection has been terminated. This protocol employs simple 3-bit packet counters to detect dropped or re-ordered packets. The counter starts at 0 for a new connection, and wraps around from 7 to 0. It does not provide error recovery strategies, since it is aimed at short-burst connections, in which case it is appropriate to disconnect and reconnect in case of failures.

This protocol does not provide keep-alives. Unresponsive remote peers may thus result in timeouts on the local side.

### Using GATT long writes

The Bluetooth specification does define a way in which a long GATT value is written in several *prepare write* commands followed by an *execute write*. This could be used in the client to server direction, but no such mechanism exists for notifications/indications. Long writes also do not carry performance benefits, since the writes are split in similarly sized packets. Long writes may also not be supported by all BLE stacks. For simplicity, this protocol uses the same scheme for splitting messages in both directions and does not use long writes.

## Base UUID

UUIDs for this service relative to a base UUID: `00000000-0004-1000-8000-001A11000100` (allocated from [here](https://wiki.corp.google.com/twiki/bin/view/Main/BluetoothUuidAllocations)). Any 16-bit UUID defined below should be expanded to a full 128-bit UUID by setting bytes 2-3 in the base UUID:
`XXYY` -> `0000XXYY-0004-1000-8000-001A11000100`

UUIDs must always be compared using their full 128 bit form. UUIDs in this doc are not to be confused with Bluetooth LE short UUIDs, which use a different base UUID.

## Service UUID

The service UUID of the GATT service defined in this doc shall be `0100` relative to the above base UUID, or in full: `00000100-0004-1000-8000-001A11000100`.

## Characteristics

| UUID | Name | Mnemonic | Properties | Security |
| :--- | :--- | :--- | :--- | :--- |
| `0101` | Client TX | `TX` | Write | None |
| `0102` | Client RX | `RX` | Indicate | None |

The socket pair of characteristics is used for control and data messages, using confirmed write and indicate operations.

## Socket

The `RX` and `TX` pair is used to pass arbitrary packets of data between the GATT client and the GATT server (not to be confused with the roles of a Weave client and server). The client transmits data to the server by issuing writes on the `TX` characteristic (i.e. "receive" and "transmit" refer to the perspective of the client), and receives data from the server by observing indications on the `RX` characteristic.

Packets sent on the `TX` and `RX` fall into two categories: Control packets and Data packets. Both packet types carry a single header byte. The high nibble indicates the packet type and a packet counter. Separate counters are maintained for each direction of the socket, and counters wrap around to zero. Both packet types share the same counter sequence.

Note that length fields are not included. The protocol relies on the underlying Bluetooth stack reporting the length of packets.

### Control packets

Control packets are used for connection establishment, error signaling, and for future extensions. Control packets have the following layout.

The low nibble specifies a control command number. Each command is defined in the following table. Some commands carry a payload, which immediately follows the header byte. Integer types are encoded in network byte order (MSB first).

| Cmd # | Description | Payload |
| :--- | :--- | :--- |
| 0 | Connection request | Minimum supported version. (uint16). Maximum supported version. (uint16). Maximum packet size in bytes (uint16). Data (up to 13 bytes). |
| 1 | Connection confirm | Selected protocol version. (uint16). Selected packet size in bytes (uint16). Data (up to 15 bytes). |
| 2 | Close connection | Reason for close (uint16): `0x00`: Close without error `0x01`: Unknown error `0x02`: No common version supported `0x03`: Received packet out of sequence (wrong sequence number or first/last flag) `0x80`: Application error |
| 3-15 | Reserved for future use | |

### Data packets

Data packets are used for transmitting data and have the following layout.

Data packets and control packets share the same packet counter sequence. A separate sequence is maintained for each peer. The `f` and `l` bits are explained in the following sections.

### Connection establishment

After establishing a GATT connection, the GATT client subscribes for indications on `CLIENT RX`, and initiates a connection by writing a Connection request on `CLIENT_TX`. The server confirms the connection by indicating a Connection confirm packet on `CLIENT_RX`.

The Connection request packet contains a range of protocol versions supported by the sender. The receiver shall select the highest version in that range that it supports, and declare that version in the Connection response. If the receiver does not support any version in the requested range, it shall respond with a Close packet with reason set to 2 (no common version supported) and disconnect.

For now, the only defined version is version 1 (`0x00 0x01`).

The payload of the connection request and confirmation is also used to establish the maximum packet size. In most cases, both the client and server would set this value to `ATT_MTU-3`, since GATT uses 3 bytes. If the client is unable to observe the `ATT_MTU` value of the underlying Bluetooth stack, it should set the payload of the connection request to zero.

The server selects the maximum packet size as follows:

- If the received connection request specifies a non-zero maximum packet size:
  - If the server can observe `ATT_MTU`, it selects the minimum of `ATT_MTU-3` and the maximum packet size specified by the client in the connection request.
  - If the server cannot observe `ATT_MTU`, it selects the maximum size specified by the client in the connection request.
- If the received connection request specifies zero for the maximum packet size (which means the client doesn't know the underlying `ATT_MTU`):
  - If the server can observe `ATT_MTU`, it selects `ATT_MTU-3`.
  - If the server cannot observe `ATT_MTU`, it selects 20.

The maximum packet size is the maximum size for entire packets as defined in this protocol, including the header byte.

Both the connection request and connection response packets may contain additional data. This shall be delivered to the application as the first *message* of the connection in either direction, but only after a connection is successfully established. Note: The data in connection request and connection response is a full message, not a packet in the fragmentation and reassembly described below. The purpose of this feature is to minimize the latency of setting up a connection, where e.g. the first packets are a handshake for setting up encryption.

### Data transmission

Data is exchanged in discrete *messages* by writing and indicating data packets on the `RX`/`TX` pair of characteristics. Since each packet can only carry (`max packet size - 1`) bytes of data, larger messages are split into packages. Each fragment of a message, except possibly the last one, shall be (`max packet size - 1`) in length.

The header byte of a data packet should be set as follows:

- A three bit packet counter. This allows early detection of dropped, duplicate, or re-ordered packets. A future version may define recovery strategies. This counter is incremented for each packet, and wraps around after 7. The counter sequence is shared with control packets, but separate sequences are maintained for each peer. Counters shall start at 1 on each side after the Connection request and Connection response packets are exchanged.
- A *first packet* flag, set on the first packet of a new message.
- A *last packet* flag, set on the last packet of a new message.

A single packet message has both the first packet and last packet flags set.

It is an error for a peer to send a packet marked as first packet if the previous packet was not a last packet. It is also an error to send a packet marked as last packet without a matching first packet earlier in the sequence.

### Connection teardown

Either side may disconnect the underlying BLE connection to disconnect. If able, the side initiating a disconnect should send a Close control packet indicating the reason. It is possible to reuse a BLE connection for multiple connections in this protocol. For this, both sides simply re-initialize and exchange another connection request / connection response pair.

A server disconnects by directly closing the underlying Bluetooth connection.