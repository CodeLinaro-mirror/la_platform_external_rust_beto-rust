// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! A client that demonstrates RFC 8323 features including BERT and signaling.

#![allow(clippy::unwrap_used)]
#![allow(missing_docs)]

use std::sync::Arc;
use tokio::time::Duration;
use up_coap::*;

const ECHO_PATH: &str = "echo";
const LARGE_PATH: &str = "large";

#[tokio::main]
async fn main() {
    let _ = env_logger::try_init();
    println!("Connecting to RFC 8323 server at 127.0.0.1:5684 (TCP)...");

    let stream = match tokio::net::TcpStream::connect("127.0.0.1:5684").await {
        Ok(s) => s,
        Err(e) => {
            println!("Failed to connect to server: {e}. Is the server running?");
            return;
        }
    };

    let (reader, writer) = stream.into_split();
    let transport = Box::new(StreamTransport::new(
        Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        None,
    ));
    let client: Arc<dyn CoapClient> = match new_client(transport, AuthMode::Unauthenticated).await {
        Ok(c) => c.into(),
        Err(e) => {
            println!("Failed to create CoAP client: {e}");
            return;
        }
    };

    match client.export_tls_keying_material(16, "test").await {
        Ok(key) => {
            println!("Exported Client Keying Material (len=16, label='test'): {key:x?}");
        }
        Err(e) => println!("Failed to export Client Keying Material: {e:?}"),
    }

    println!("--- Step 1: Signaling (Ping) ---");
    match client.ping().await {
        Ok(_) => println!("Ping successful! Received matching Pong."),
        Err(e) => println!("Ping failed: {e}"),
    }

    println!("\n--- Step 2: BERT Block1 (Large Upload) ---");
    let upload_size = 768 * 1024; // 768 KB (should trigger BERT if limit is small)
    println!("Uploading {upload_size} bytes to /{ECHO_PATH}...");
    let upload_data = vec![0xCC; upload_size];
    let request = CoapRequest::new(CoapCode::Post, ECHO_PATH, Some(upload_data.clone()));

    match client.send_request(request).await {
        Ok(resp) => {
            println!("Upload complete. Response code: {:?}", resp.code());
            let payload = resp.payload().unwrap_or(&[]);
            if payload == upload_data {
                println!("SUCCESS: Echoed payload matches exactly ({} bytes).", payload.len());
            } else {
                println!(
                    "FAILURE: Echoed payload mismatch! Expected {}, got {}",
                    upload_size,
                    payload.len()
                );
            }
        }
        Err(e) => println!("Upload failed: {e}"),
    }

    println!("\n--- Step 3: BERT Block2 (Large Download) ---");
    println!("Requesting large resource from /{LARGE_PATH}...");
    let get_request = CoapRequest::new(CoapCode::Get, LARGE_PATH, None);

    match client.send_request(get_request).await {
        Ok(resp) => {
            let payload = resp.payload().unwrap_or(&[]);
            println!("Download complete. Received {} bytes.", payload.len());
            if payload.iter().all(|&b| b == 0xBB) && !payload.is_empty() {
                println!("SUCCESS: Reassembled payload is correct.");
            } else {
                println!("FAILURE: Payload data corruption or empty.");
            }
        }
        Err(e) => println!("Download failed: {e}"),
    }

    println!("\n--- Step 4: Concurrency (Interleaved BERT) ---");
    let mut handles = vec![];
    for i in 0..3 {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            let size = 256 * 1024;
            let pattern = 0x10 + i;
            let data = vec![pattern as u8; size];
            let req = CoapRequest::new(CoapCode::Put, ECHO_PATH, Some(data.clone()));
            println!("Task {i}: Starting {size} byte transfer...");
            let res = c.send_request(req).await.unwrap();
            if res.payload() == Some(data.as_slice()) {
                println!("Task {i}: SUCCESS (Interleaved transfer verified)");
            } else {
                println!("Task {i}: FAILURE (Data corruption)");
            }
        }));
    }
    for h in handles {
        let _ = h.await;
    }

    println!("\n--- Step 5: Graceful Release ---");
    match client.release().await {
        Ok(_) => println!("Release signal sent. Shutting down."),
        Err(e) => println!("Release failed: {e}"),
    }

    println!("\n--- Step 6: Throughput Benchmark (10MB) ---");
    // Create a new client for benchmark to ensure a fresh connection
    let stream = tokio::net::TcpStream::connect("127.0.0.1:5684").await.unwrap();
    let (reader, writer) = stream.into_split();
    let transport = Box::new(StreamTransport::new(
        Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        None,
    ));
    let bench_client: Arc<dyn CoapClient> =
        new_client(transport, AuthMode::Unauthenticated).await.unwrap().into();

    let bench_size = 10 * 1024 * 1024; // 10 MB
    let bench_data = vec![0xDD; bench_size];
    println!("Benchmarking 10MB upload to /echo...");

    let start = tokio::time::Instant::now();
    let request = CoapRequest::new(CoapCode::Post, ECHO_PATH, Some(bench_data));
    match bench_client.send_request(request).await {
        Ok(_) => {
            let elapsed = start.elapsed();
            let mbps = (bench_size as f64 * 8.0) / (elapsed.as_secs_f64() * 1_000_000.0);
            println!("10MB Upload SUCCESS in {elapsed:.2?}");
            println!("Throughput: {mbps:.2} Mbps");
        }
        Err(e) => println!("Benchmark upload failed: {e}"),
    }

    println!("\nBenchmarking 10MB download from /large...");
    let start = tokio::time::Instant::now();
    let get_request = CoapRequest::new(CoapCode::Get, LARGE_PATH, None);
    match bench_client.send_request(get_request).await {
        Ok(resp) => {
            let elapsed = start.elapsed();
            let payload_len = resp.payload().map(|p| p.len()).unwrap_or(0);
            if payload_len == bench_size {
                let mbps = (payload_len as f64 * 8.0) / (elapsed.as_secs_f64() * 1_000_000.0);
                println!("10MB Download SUCCESS in {elapsed:.2?}");
                println!("Throughput: {mbps:.2} Mbps");
            } else {
                println!("10MB Download FAILURE: Received {payload_len} bytes");
            }
        }
        Err(e) => println!("Benchmark download failed: {e}"),
    }

    let _ = bench_client.release().await;
    // Give a moment for the release to be sent before process exits
    tokio::time::sleep(Duration::from_millis(100)).await;
    println!("Done.");
}
