# Running `up_coap` Example Test Programs

The `up_coap` crate contains standalone client and server examples that serve as end-to-end integration test programs to verify connection establishment, CoAP reliable signaling, blockwise transfers (BERT), and TLS key derivation.

All commands must be run from the `google3/` workspace root.

---

## 1. Standard Client and Server

These programs verify basic UDP and TCP connection functionality.

### 1.1 Start the Server
The server runs continuously, listening for UDP packets on `127.0.0.1:9999` and TCP connections on `0.0.0.0:5684`.
```bash
blaze run //third_party/beto_core/nearby/unified_protocol/up_coap:server
```

### 1.2 Run the Client
In a separate terminal, run the client. It will automatically connect to the server over both UDP and TCP, send request payloads, and assert that the echoed responses are correct.
```bash
blaze run //third_party/beto_core/nearby/unified_protocol/up_coap:client
```

### 1.3 Purpose of the Test
*   Verifies basic UDP packet transmission and reception.
*   Verifies TCP stream transport establishment, reliable framing, and teardown.
*   Verifies payload data integrity for unsegmented transfers.

---

## 2. RFC 8323 (Reliable CoAP) Client and Server

These programs verify advanced features of CoAP over reliable transports (RFC 8323) including capabilities negotiation, signaling, blockwise (BERT) fragmentation, and TLS key exporting.

### 2.1 Start the Server
The server listens for reliable TCP connections on `0.0.0.0:5684` and automatically spawns concurrent handlers for incoming requests.
```bash
blaze run //third_party/beto_core/nearby/unified_protocol/up_coap:rfc8323_server
```

### 2.2 Run the Client
In a separate terminal, run the client. It executes a structured suite of test steps:
```bash
blaze run //third_party/beto_core/nearby/unified_protocol/up_coap:rfc8323_client
```

### 2.3 Purpose & Steps of the Test
The client performs the following verification steps sequentially:
1.  **TLS Key Exporting**: Instantly exports and prints a 16-byte key with label `"test"` to stdout (e.g. `[f2, c2, 26, ...]`). You should verify that the server's output prints the **identical key** for the connection.
2.  **Signaling (Ping)**: Sends an RFC 8323 Ping frame and awaits a matching Pong response.
3.  **BERT Block1 (Large Upload)**: Uploads a large 768 KB payload using Blockwise Transfer, verifying proper fragmentation.
4.  **BERT Block2 (Large Download)**: Requests and downloads a 10 MB payload from the server, verifying reassembly.
5.  **Concurrency (Interleaved BERT)**: Spawns 3 tasks that send interleaved requests concurrently over the same TCP connection, verifying that multiplexing works without blocking.
6.  **Graceful Release**: Sends a signaling Release frame to notify the server of graceful connection termination.
7.  **Throughput Benchmark**: Measures and prints the transfer speed for uploading and downloading 10 MB payloads (e.g., in Mbps).

---

## 3. Automated Verification via Presubmit

You can run the automated presubmit verification script to run all unit/integration tests and execute both client/server examples automatically:
```bash
./experimental/users/wklin/skills/up_coap_presubmit/scripts/presubmit.sh
```

### Purpose of the script:
*   Builds all targets in release mode and runs all package tests.
*   Runs the standard `server` vs `client` E2E test.
*   Runs the `rfc8323_server` vs `rfc8323_client` E2E test, parses their outputs, and **asserts that the exported TLS keying material matches exactly** on both client and server.
*   Enforces `cargo fmt`, `clippy` checks, and `buildifier` BUILD format checks.
