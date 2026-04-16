// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use crate::fakes::{MockReadResult, MockReader, MockWriter};
use crate::medium::utils::{generate_port, AsyncReader, AsyncWriter, MAX_PORT, MIN_PORT};
use std::io::{Error, ErrorKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn test_generate_port_range() {
    for i in 0..100 {
        let port = generate_port(&format!("test-{i}"));
        assert!(port >= MIN_PORT as u16);
        assert!(port <= MAX_PORT as u16);
    }
}

#[test]
fn test_generate_port_deterministic() {
    let input = "same-input";
    let port1 = generate_port(input);
    let port2 = generate_port(input);
    assert_eq!(port1, port2);
}

#[tokio::test]
async fn test_async_reader_single_read() {
    let data = b"hello".to_vec();
    let mock_reader = MockReader::new(vec![MockReadResult::Data(data.clone())]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));
    let mut buffer = vec![0; 5];
    let _ = async_reader.read_exact(&mut buffer).await.unwrap();
    assert_eq!(buffer, data);
}

#[tokio::test]
async fn test_async_reader_multiple_reads_chunked() {
    let data1 = b"hello ".to_vec();
    let data2 = b"world".to_vec();
    let full_data = [data1.as_slice(), data2.as_slice()].concat();

    let mock_reader =
        MockReader::new(vec![MockReadResult::Data(data1), MockReadResult::Data(data2)]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));

    let mut buffer = [0; 3];
    let mut result = Vec::new();

    loop {
        let n = async_reader.read(&mut buffer).await.unwrap();
        if n == 0 {
            break;
        }
        result.extend_from_slice(&buffer[..n]);
    }

    assert_eq!(result, full_data);
}

#[tokio::test]
async fn test_async_reader_eof() {
    let data = b"some data".to_vec();
    let mock_reader = MockReader::new(vec![MockReadResult::Data(data.clone())]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));

    let mut buffer = vec![0; data.len()];
    let _ = async_reader.read_exact(&mut buffer).await.unwrap();
    assert_eq!(buffer, data);

    // Now we should get EOF
    let len = async_reader.read(&mut buffer).await.unwrap();
    assert_eq!(len, 0);
}

#[tokio::test]
async fn test_async_reader_error() {
    let error = Error::other("test error");
    let mock_reader = MockReader::new(vec![MockReadResult::Error(error)]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));

    let mut buffer = vec![0; 5];
    let result = async_reader.read(&mut buffer).await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Other);
    assert_eq!(err.to_string(), "test error");
}

#[tokio::test]
async fn test_async_reader_error_after_data() {
    let data = b"some data".to_vec();
    let error = Error::new(ErrorKind::Interrupted, "interrupted");
    let mock_reader =
        MockReader::new(vec![MockReadResult::Data(data.clone()), MockReadResult::Error(error)]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));

    let mut buffer = vec![0; data.len()];
    let _ = async_reader.read_exact(&mut buffer).await.unwrap();
    assert_eq!(buffer, data);

    let result = async_reader.read(&mut buffer).await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Interrupted);
}

#[tokio::test]
async fn test_async_reader_empty_read() {
    let mock_reader = MockReader::new(vec![]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));
    let mut buffer = [0; 10];
    let n = async_reader.read(&mut buffer).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn test_async_reader_read_to_empty_buf() {
    let data = b"hello world".to_vec();
    let mock_reader = MockReader::new(vec![MockReadResult::Data(data)]);
    let mut async_reader = AsyncReader::new(Box::new(mock_reader));

    let mut buffer = vec![];
    let result = async_reader.read(&mut buffer).await.unwrap();

    assert_eq!(result, 0);
}

#[tokio::test]
async fn test_async_writer_single_write() {
    let mock_writer = MockWriter::new(false, false);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer.clone()));
    let data = b"hello".to_vec();

    async_writer.write_all(&data).await.unwrap();
    async_writer.shutdown().await.unwrap();

    assert_eq!(mock_writer.written_data(), data);
}

#[tokio::test]
async fn test_async_writer_multiple_writes() {
    let mock_writer = MockWriter::new(false, false);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer.clone()));
    let data1 = b"hello ".to_vec();
    let data2 = b"world".to_vec();
    let full_data = [data1.as_slice(), data2.as_slice()].concat();

    async_writer.write_all(&data1).await.unwrap();
    async_writer.write_all(&data2).await.unwrap();
    async_writer.shutdown().await.unwrap();

    assert_eq!(mock_writer.written_data(), full_data);
}

#[tokio::test]
async fn test_async_writer_flush() {
    let mock_writer = MockWriter::new(false, false);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer.clone()));
    let data = b"hello".to_vec();

    async_writer.write_all(&data).await.unwrap();
    async_writer.flush().await.unwrap();
    assert_eq!(mock_writer.written_data(), data);

    async_writer.shutdown().await.unwrap();
}

#[tokio::test]
async fn test_async_writer_close() {
    let mock_writer = MockWriter::new(false, false);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer));

    async_writer.shutdown().await.unwrap();

    // Writing after close should fail.
    let result = async_writer.write_all(b"test").await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_async_writer_error_on_write() {
    let mock_writer = MockWriter::new(true, false);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer));
    let data = b"hello".to_vec();

    let result = async_writer.write_all(&data).await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Other);
    assert_eq!(err.to_string(), "write error");
}

#[tokio::test]
async fn test_async_writer_error_on_flush() {
    let mock_writer = MockWriter::new(false, true);
    let mut async_writer = AsyncWriter::new(Box::new(mock_writer));
    let data = b"hello".to_vec();

    async_writer.write_all(&data).await.unwrap();
    let result = async_writer.flush().await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Other);
    assert_eq!(err.to_string(), "flush error");
}

#[tokio::test]
async fn test_async_reader_buffer_overflow_handling() {
    use std::time::Duration;
    struct SlowReader;
    impl std::io::Read for SlowReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_millis(100));
            for (i, element) in buf.iter_mut().enumerate() {
                *element = i as u8;
            }
            Ok(buf.len())
        }
    }

    let mut async_reader = AsyncReader::new(Box::new(SlowReader));

    let mut buf1 = [0u8; 10];
    // 1. Initiate read but cancel it almost immediately.
    // The AsyncReader will spawn a task with 10 bytes buffer.
    tokio::select! {
        _ = async_reader.read(&mut buf1) => {},
        _ = tokio::time::sleep(Duration::from_millis(10)) => {},
    }

    // 2. Wait for the background task to finish.
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 3. Read with a smaller buffer (5 bytes). Should not panic.
    let mut buf2 = [0u8; 5];
    let n = async_reader.read(&mut buf2).await.unwrap();
    assert_eq!(n, 5);
    assert_eq!(buf2, [0, 1, 2, 3, 4]);

    // 4. Read the remaining 5 bytes.
    let mut buf3 = [0u8; 5];
    let n = async_reader.read(&mut buf3).await.unwrap();
    assert_eq!(n, 5);
    assert_eq!(buf3, [5, 6, 7, 8, 9]);
}
