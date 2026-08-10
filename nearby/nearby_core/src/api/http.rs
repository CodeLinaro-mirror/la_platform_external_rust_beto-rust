// Copyright 2026 Google LLC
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

use crate::api::DeviceToDeviceError;
use async_trait::async_trait;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use tokio::io::{AsyncRead, AsyncWrite};

/// Represents an HTTP request.
///
/// This is a simplified HTTP request used for peer-to-peer communication.
pub struct HttpRequest {
    method: HttpMethod,
    path: String,
    header: Header,
    body: Option<HttpBody>,
}

impl HttpRequest {
    /// Returns a new builder for creating an `HttpRequest`.
    pub fn builder(method: HttpMethod, path: impl Into<String>) -> HttpRequestBuilder {
        HttpRequestBuilder::new(method, path)
    }

    /// Returns the HTTP method.
    pub fn method(&self) -> HttpMethod {
        self.method
    }

    /// Returns the request path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the request header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Returns the request body, if any.
    pub fn body(&mut self) -> Option<&mut HttpBody> {
        self.body.as_mut()
    }

    /// Takes and returns the request body, if any, leaving `None` in its place.
    pub fn take_body(&mut self) -> Option<HttpBody> {
        self.body.take()
    }
}

/// Builder for creating an [`HttpRequest`].
pub struct HttpRequestBuilder {
    method: HttpMethod,
    path: String,
    headers: HashMap<String, String>,
    content_type: String,
    length_encoding: LengthEncoding,
    body: Option<Box<dyn AsyncRead + Send + Sync + Unpin + 'static>>,
}

impl HttpRequestBuilder {
    /// Creates a new builder with the specified method and path.
    pub fn new(method: HttpMethod, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: HashMap::new(),
            content_type: "application/octet-stream".into(),
            length_encoding: LengthEncoding::Chunked,
            body: None,
        }
    }

    /// Sets the path of the request.
    pub fn set_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// Adds a header to the request.
    pub fn add_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let _ = self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the `Content-Type` header and internal content type tracker.
    pub fn set_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = content_type.into();
        self
    }

    /// Sets the body of the request as an asynchronous reader.
    pub fn set_body(mut self, body: impl AsyncRead + Send + Sync + Unpin + 'static) -> Self {
        self.body = Some(Box::new(body));
        self
    }

    /// Sets how the body length is encoded (e.g., Chunked or Fixed).
    pub fn set_length_encoding(mut self, length_encoding: LengthEncoding) -> Self {
        self.length_encoding = length_encoding;
        self
    }

    /// Builds and returns the `HttpRequest`.
    pub fn build(self) -> HttpRequest {
        HttpRequest {
            method: self.method,
            path: self.path,
            header: Header { name_value_pairs: self.headers },
            body: self.body.map(|reader| HttpBody {
                content_type: self.content_type,
                encoding: self.length_encoding,
                reader,
            }),
        }
    }
}

/// Represents the body of an HTTP request or response.
///
/// The body data is provided as an [`AsyncRead`] stream.
pub struct HttpBody {
    content_type: String,
    encoding: LengthEncoding,
    reader: Box<dyn AsyncRead + Send + Sync + Unpin + 'static>,
}

impl HttpBody {
    /// Returns the content type of the body.
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// Returns the length encoding of the body.
    pub fn encoding(&self) -> LengthEncoding {
        self.encoding
    }

    /// Returns the body data reader.
    pub fn reader(&mut self) -> &mut (dyn AsyncRead + Send + Sync + Unpin + 'static) {
        &mut *self.reader
    }

    /// Consumes the `HttpBody` and returns the inner reader.
    pub fn into_reader(self) -> Box<dyn AsyncRead + Send + Sync + Unpin + 'static> {
        self.reader
    }
}

/// Defines how the length of the HTTP body is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthEncoding {
    /// The body is sent in chunks (Transfer-Encoding: chunked).
    Chunked,
    /// The body has a known fixed length (Content-Length).
    Fixed(usize),
}

/// Represents an HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    /// GET: Requests a representation of the specified resource.
    Get,
    /// POST: Submits an entity to the specified resource.
    Post,
    /// PUT: Replaces all current representations of the target resource.
    Put,
    /// DELETE: Deletes the specified resource.
    Delete,
    /// PATCH: Applies partial modifications to a resource.
    Patch,
    /// HEAD: Identical to GET but without the response body.
    Head,
    /// OPTIONS: Describes communication options for the target resource.
    Options,
    /// TRACE: Performs a message loop-back test.
    Trace,
}

/// Represents the headers of an HTTP request or response.
pub struct Header {
    name_value_pairs: HashMap<String, String>,
}

impl Header {
    /// Returns the value of the header with the specified name, if it exists.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.name_value_pairs.get(name).map(|v| v.as_str())
    }

    /// Returns an iterator over the header name-value pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.name_value_pairs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// Represents an HTTP response.
pub struct HttpResponse {
    status_code: StatusCode,
    header: Header,
    body: Option<HttpBody>,
}

impl HttpResponse {
    /// Returns a new builder for creating an `HttpResponse`.
    pub fn builder(status_code: StatusCode) -> HttpResponseBuilder {
        HttpResponseBuilder::new(status_code)
    }

    /// Returns the HTTP status code.
    pub fn status_code(&self) -> StatusCode {
        self.status_code
    }

    /// Returns the response header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Returns the response body, if any.
    pub fn body(&mut self) -> Option<&mut HttpBody> {
        self.body.as_mut()
    }

    /// Takes and returns the response body, if any, leaving `None` in its place.
    pub fn take_body(&mut self) -> Option<HttpBody> {
        self.body.take()
    }
}

/// Builder for creating an [`HttpResponse`].
pub struct HttpResponseBuilder {
    status_code: StatusCode,
    headers: HashMap<String, String>,
    content_type: String,
    length_encoding: LengthEncoding,
    body: Option<Box<dyn AsyncRead + Send + Sync + Unpin + 'static>>,
}

impl HttpResponseBuilder {
    /// Creates a new builder with the specified status code.
    pub fn new(status_code: StatusCode) -> Self {
        Self {
            status_code,
            headers: HashMap::new(),
            content_type: "application/octet-stream".into(),
            length_encoding: LengthEncoding::Chunked,
            body: None,
        }
    }

    /// Adds a header to the response.
    pub fn add_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let _ = self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the `Content-Type` header and internal content type tracker.
    pub fn set_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = content_type.into();
        self
    }

    /// Sets the body of the response as an asynchronous reader.
    pub fn set_body(mut self, body: impl AsyncRead + Send + Sync + Unpin + 'static) -> Self {
        self.body = Some(Box::new(body));
        self
    }

    /// Sets how the body length is encoded.
    pub fn set_length_encoding(mut self, length_encoding: LengthEncoding) -> Self {
        self.length_encoding = length_encoding;
        self
    }

    /// Builds and returns the `HttpResponse`.
    pub fn build(self) -> HttpResponse {
        HttpResponse {
            status_code: self.status_code,
            header: Header { name_value_pairs: self.headers },
            body: self.body.map(|reader| HttpBody {
                content_type: self.content_type,
                encoding: self.length_encoding,
                reader,
            }),
        }
    }
}

/// Represents an HTTP status code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusCode(u16);

impl StatusCode {
    /// Returns a `StatusCode` representing 200 OK.
    pub fn ok() -> Self {
        Self(200)
    }

    /// Creates a new `StatusCode` from a 16-bit integer.
    pub fn new(code: u16) -> Self {
        Self(code)
    }

    /// Returns the status code as a 16-bit integer.
    pub fn as_u16(&self) -> u16 {
        self.0
    }
}

/// Trait for a WebTransport session.
///
/// WebTransport is a protocol that provides HTTP/3-style bidirectional streams
/// and unreliable datagrams.
#[async_trait]
pub trait WebTransportSession: Send + Sync {
    /// Opens a new bidirectional stream.
    async fn open_bi(&self) -> Result<(SendStream, RecvStream), DeviceToDeviceError>;

    /// Opens a new unidirectional stream.
    async fn open_uni(&self) -> Result<SendStream, DeviceToDeviceError>;

    /// Accepts an incoming bidirectional stream.
    async fn accept_bi(&self) -> Result<(SendStream, RecvStream), DeviceToDeviceError>;

    /// Accepts an incoming unidirectional stream.
    async fn accept_uni(&self) -> Result<RecvStream, DeviceToDeviceError>;

    /// Sends a datagram.
    async fn send_datagram(&self, data: &[u8]) -> Result<(), DeviceToDeviceError>;

    /// Receives a datagram.
    async fn receive_datagram(&self) -> Result<Vec<u8>, DeviceToDeviceError>;
}

/// A stream for receiving data in a WebTransport session.
pub struct RecvStream(pub(crate) Box<dyn AsyncRead + Send + Sync + Unpin + 'static>);

impl Deref for RecvStream {
    type Target = dyn AsyncRead + Send + Sync + Unpin + 'static;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl DerefMut for RecvStream {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.0
    }
}

/// A stream for sending data in a WebTransport session.
pub struct SendStream(pub(crate) Box<dyn AsyncWrite + Send + Sync + Unpin + 'static>);

impl Deref for SendStream {
    type Target = dyn AsyncWrite + Send + Sync + Unpin + 'static;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl DerefMut for SendStream {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.0
    }
}
