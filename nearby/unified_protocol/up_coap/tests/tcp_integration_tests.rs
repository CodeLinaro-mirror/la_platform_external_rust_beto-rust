// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the \"License\");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an \"AS IS\" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(missing_docs)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::indexing_slicing)]
#![allow(clippy::useless_vec)]

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use up_coap::*;

#[tokio::test]
async fn test_tcp_stream_transport_wrapper() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let client_handle = tokio::spawn(async move {
        let mut stream = TcpStream::connect(addr).await.unwrap();

        // 1. Normal packet (Total Len=6, Code=1, Payload="hello")
        // Header: (5 << 4) | 0 = 0x50. Code: 0x01.
        let mut p1 = vec![0x50, 0x01];
        p1.extend_from_slice(b"hello");
        stream.write_all(&p1).await.unwrap();

        // 2. 1-byte extended length (Total Len=16, Code=1, Payload=15 bytes)
        // Header: (13 << 4) | 0 = 0xD0. Ext: 15 - 13 = 2 (0x02). Code: 0x01.
        let mut p2 = vec![0xD0, 0x02, 0x01];
        p2.extend_from_slice(&vec![b'A'; 15]);
        stream.write_all(&p2).await.unwrap();

        // 3. 2-byte extended length (Total Len=301, Code=1, Payload=300 bytes)
        // Header: (14 << 4) | 0 = 0xE0. Ext: 300 - 269 = 31 (0x00, 0x1F). Code: 0x01.
        let mut p3 = vec![0xE0, 0x00, 0x1F, 0x01];
        p3.extend_from_slice(&vec![b'B'; 300]);
        stream.write_all(&p3).await.unwrap();

        stream.flush().await.unwrap();
    });

    let (server_stream, _) = listener.accept().await.unwrap();
    let (reader, writer) = server_stream.into_split();
    let wrapper = StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        None,
    );

    // Verify 1st packet
    let res1 = wrapper.recv().await.unwrap();
    assert_eq!(res1.len(), 7); // 1 (hdr) + 6 (body)
    assert_eq!(res1[0], 0x50);
    assert_eq!(&res1[2..], b"hello");

    // Verify 2nd packet
    let res2 = wrapper.recv().await.unwrap();
    assert_eq!(res2.len(), 18); // 1 (hdr) + 1 (ext) + 16 (body)
    assert_eq!(res2[0], 0xD0);
    assert_eq!(res2[1], 0x02);
    assert_eq!(&res2[3..], &vec![b'A'; 15]);

    // Verify 3rd packet
    let res3 = wrapper.recv().await.unwrap();
    assert_eq!(res3.len(), 304); // 1 (hdr) + 2 (ext) + 301 (body)
    assert_eq!(res3[0], 0xE0);
    assert_eq!(&res3[4..], &vec![b'B'; 300]);

    client_handle.await.unwrap();
}
