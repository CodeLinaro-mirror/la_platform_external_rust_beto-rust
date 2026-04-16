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

/// Represents a method specified in a CoAP request.
///
/// These correspond to the standard RESTful methods adapted for the Constrained
/// Application Protocol (CoAP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapMethod {
    /// The GET method requests a representation of the specified resource.
    Get,
    /// The POST method submits an entity to the specified resource, often causing
    /// a change in state or side effects on the server.
    Post,
    /// The PUT method replaces all current representations of the target resource
    /// with the request payload.
    Put,
    /// The DELETE method deletes the specified resource.
    Delete,
}

/// Represents a CoAP method code.
///
/// These are the numeric values used in the CoAP message header to specify the request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapCode {
    /// The GET method (Code 0.01).
    Get = 1,
    /// The POST method (Code 0.02).
    Post = 2,
    /// The PUT method (Code 0.03).
    Put = 3,
    /// The DELETE method (Code 0.04).
    Delete = 4,
}

/// Represents a CoAP response code.
///
/// These codes indicate the result of a CoAP request, similar to HTTP status codes
/// but optimized for constrained environments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapResponseCode {
    /// 2.05 Content: The request was successful and the response contains a representation.
    Success = 69,
    /// 4.00 Bad Request: The request could not be understood by the server.
    BadRequest = 128,
    /// 4.04 Not Found: The server has not found anything matching the request path.
    NotFound = 132,
}

/// Represents a CoAP request.
///
/// A CoAP request consists of a method code, a path identifying the resource,
/// and an optional payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoapRequest {
    code: CoapCode,
    path: String,
    payload: Option<Vec<u8>>,
}

impl CoapRequest {
    /// Creates a new `CoapRequest`.
    pub fn new(code: CoapCode, path: impl Into<String>, payload: Option<Vec<u8>>) -> Self {
        Self { code, path: path.into(), payload }
    }

    /// Returns the CoAP method code.
    pub fn code(&self) -> CoapCode {
        self.code
    }

    /// Returns the request path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the request payload, if any.
    pub fn payload(&self) -> Option<&[u8]> {
        self.payload.as_deref()
    }
}

/// Represents a CoAP response.
///
/// A CoAP response includes a response code indicating the outcome and an
/// optional payload containing the requested data or error details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoapResponse {
    code: CoapResponseCode,
    payload: Option<Vec<u8>>,
}

impl CoapResponse {
    /// Creates a new `CoapResponse`.
    pub fn new(code: CoapResponseCode, payload: Option<Vec<u8>>) -> Self {
        Self { code, payload }
    }

    /// Returns the CoAP response code.
    pub fn code(&self) -> CoapResponseCode {
        self.code
    }

    /// Returns the response payload, if any.
    pub fn payload(&self) -> Option<&[u8]> {
        self.payload.as_deref()
    }
}

impl Default for CoapResponse {
    fn default() -> Self {
        Self { code: CoapResponseCode::Success, payload: None }
    }
}
