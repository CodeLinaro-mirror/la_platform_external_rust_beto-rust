// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

#[cfg(feature = "blaze")]
pub(crate) use blaze_impl::{StreamTls, Tls, TlsError};

#[cfg(not(feature = "blaze"))]
pub(crate) use fallback_impl::{StreamTls, Tls, TlsError};

pub trait KeyExporter: Send + Sync {
    fn export_keying_material(&self, out_len: usize, label: &str) -> Result<Vec<u8>, TlsError>;
}

#[cfg(feature = "blaze")]
mod blaze_impl {
    use crate::api::AuthMode;
    use crate::bssl_tls_tokio::{TokioIo, TokioTlsConnection};
    use bssl_crypto::hkdf::HkdfSha256;
    use bssl_tls::config::ProtocolVersion;
    use bssl_tls::connection::{Client, Server, TlsConnection};
    use bssl_tls::context::{TlsContextBuilder, TlsMode};
    use bssl_tls::credentials::{PskHash, TlsCredential};
    use bssl_tls::io::{AbstractReader, AbstractSocket, AbstractSocketResult, AbstractWriter};
    use log::*;
    use std::collections::VecDeque;
    use std::io;
    use std::io::Read;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::Context;
    use std::task::Poll;
    use thiserror::Error;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    const MAX_BUFFER_SIZE: usize = 64 * 1024; // 64 KB
    const DUMMY_PSK: &[u8] = &[0; 32];
    const DUMMY_IDENTITY: &[u8] = b"anonymous";

    #[derive(Debug)]
    struct TlsStream {
        read_buf: VecDeque<u8>,
        write_buf: VecDeque<u8>,
    }

    impl TlsStream {
        fn new() -> Self {
            Self { read_buf: VecDeque::new(), write_buf: VecDeque::new() }
        }
    }

    #[derive(Clone, Debug)]
    struct SharedTlsStream(Arc<Mutex<TlsStream>>);

    impl AbstractReader for SharedTlsStream {
        fn read(
            &mut self,
            _async_ctx: Option<&mut Context<'_>>,
            buf: &mut [u8],
        ) -> AbstractSocketResult {
            let mut inner = self.0.lock().expect("Failed to lock TlsStream");
            if inner.read_buf.is_empty() {
                return AbstractSocketResult::Retry;
            }
            let n = inner.read_buf.read(buf).unwrap_or(0);
            AbstractSocketResult::Ok(n)
        }
    }

    impl AbstractWriter for SharedTlsStream {
        fn write(
            &mut self,
            _async_ctx: Option<&mut Context<'_>>,
            buf: &[u8],
        ) -> AbstractSocketResult {
            let mut inner = self.0.lock().expect("Failed to lock TlsStream");
            let space_left = MAX_BUFFER_SIZE.saturating_sub(inner.write_buf.len());
            if space_left == 0 {
                return AbstractSocketResult::Retry;
            }
            let to_write = buf.len().min(space_left);
            inner.write_buf.extend(&buf[..to_write]);
            AbstractSocketResult::Ok(to_write)
        }
        fn flush(&mut self, _async_ctx: Option<&mut Context<'_>>) -> AbstractSocketResult {
            AbstractSocketResult::Ok(0)
        }
    }

    impl AbstractSocket for SharedTlsStream {}

    enum TlsState {
        Client(TlsConnection<Client, TlsMode>),
        Server(TlsConnection<Server, TlsMode>),
        #[allow(dead_code)]
        Error(String),
    }

    #[derive(Debug, Error)]
    pub enum TlsError {
        #[error("TLS configuration error: {0}")]
        Configuration(String),
        #[error("TLS connection error: {0}")]
        Connection(String),
        #[error("TLS IO setup error: {0}")]
        IoSetup(String),
        #[error("TLS handshake error: {0}")]
        Handshake(String),
        #[error("TLS keying material export error: {0}")]
        KeyingMaterial(String),
        #[error("TLS feature not implemented: {0}")]
        NotImplemented(String),
        #[error("TLS internal error: {0}")]
        Internal(String),
    }

    pub struct Tls {
        state: Mutex<TlsState>,
        stream: Arc<Mutex<TlsStream>>,
    }

    impl Tls {
        pub fn new(auth_mode: AuthMode, is_client: bool) -> Result<Self, TlsError> {
            let context = configure_bssl_context(&auth_mode)?;
            let stream = Arc::new(Mutex::new(TlsStream::new()));

            let state = if is_client {
                let mut builder = context.new_client_connection();

                if matches!(auth_mode, AuthMode::PreSharedKey { .. } | AuthMode::Unauthenticated) {
                    builder.with_certificate_verification_mode(
                        bssl_tls::credentials::CertificateVerificationMode::None,
                    );
                }

                let mut connection = builder.build();
                connection
                    .set_io(SharedTlsStream(stream.clone()))
                    .map_err(|e| TlsError::IoSetup(format!("Failed to set IO: {e}")))?;
                TlsState::Client(connection)
            } else {
                let mut connection = context.new_server_connection().build();
                connection
                    .set_io(SharedTlsStream(stream.clone()))
                    .map_err(|e| TlsError::IoSetup(format!("Failed to set IO: {e}")))?;
                TlsState::Server(connection)
            };

            Ok(Self { state: Mutex::new(state), stream })
        }

        pub fn step(&self) {
            let mut state = self.state.lock().expect("Failed to lock Tls state");
            match &mut *state {
                TlsState::Client(conn) => {
                    match conn.do_handshake() {
                        Ok(Some(bssl_tls::errors::TlsRetryReason::WantRead))
                        | Ok(Some(bssl_tls::errors::TlsRetryReason::WantWrite)) => {
                            // Ignore non-fatal retry errors
                        }
                        Ok(Some(other_reason)) => {
                            *state = TlsState::Error(format!(
                                "Unexpected handshake pending reason: {other_reason:?}"
                            ));
                            debug!("TLS client handshake pending: {other_reason:?}");
                        }
                        Ok(None) => {
                            // Handshake completed
                        }
                        Err(e) => {
                            *state = TlsState::Error(e.to_string());
                            debug!("TLS client handshake error: {e}");
                        }
                    }
                }
                TlsState::Server(conn) => {
                    match conn.do_handshake() {
                        Ok(Some(bssl_tls::errors::TlsRetryReason::WantRead))
                        | Ok(Some(bssl_tls::errors::TlsRetryReason::WantWrite)) => {
                            // Ignore non-fatal retry errors
                        }
                        Ok(Some(other_reason)) => {
                            *state = TlsState::Error(format!(
                                "Unexpected handshake pending reason: {other_reason:?}"
                            ));
                            debug!("TLS server handshake pending: {other_reason:?}");
                        }
                        Ok(None) => {
                            // Handshake completed
                        }
                        Err(e) => {
                            *state = TlsState::Error(e.to_string());
                            debug!("TLS server handshake error: {e}");
                        }
                    }
                }
                _ => {}
            }
        }

        pub fn is_handshake_done(&self) -> bool {
            match &mut *self.state.lock().expect("Failed to lock Tls state") {
                TlsState::Client(conn) => conn.established().is_some(),
                TlsState::Server(conn) => conn.established().is_some(),
                _ => false,
            }
        }

        pub fn has_error(&self) -> bool {
            let state = self.state.lock().expect("Failed to lock Tls state");
            matches!(&*state, TlsState::Error(_))
        }

        pub fn get_error(&self) -> Option<String> {
            let state = self.state.lock().expect("Failed to lock Tls state");
            if let TlsState::Error(e) = &*state {
                debug!("TLS get_error: {e}");
                Some(e.clone())
            } else {
                debug!("TLS has no error");
                None
            }
        }

        pub fn push_network_data(&self, data: &[u8]) -> Result<(), TlsError> {
            let mut stream = self.stream.lock().expect("Failed to lock TlsStream");
            if stream.read_buf.len() + data.len() > MAX_BUFFER_SIZE {
                return Err(TlsError::Internal("Buffer limit exceeded".to_string()));
            }
            stream.read_buf.extend(data);
            Ok(())
        }

        pub fn pull_network_data(&self) -> Vec<u8> {
            let mut stream = self.stream.lock().expect("Failed to lock TlsStream");
            let mut data = vec![];
            while let Some(b) = stream.write_buf.pop_front() {
                data.push(b);
            }
            data
        }

        pub fn export_keying_material(
            &self,
            out_len: usize,
            label: &str,
        ) -> Result<Vec<u8>, TlsError> {
            let mut state = self.state.lock().expect("Failed to lock Tls state");
            let mut buf = vec![0u8; out_len];
            let label_c =
                std::ffi::CString::new(label).map_err(|e| TlsError::Internal(e.to_string()))?;

            match &mut *state {
                TlsState::Client(conn) => {
                    if let Some(established) = conn.established() {
                        established.export_keying_material(&label_c, None, &mut buf).map_err(
                            |e| {
                                TlsError::KeyingMaterial(format!(
                                    "Failed to export keying material: {e}"
                                ))
                            },
                        )?;
                    } else {
                        return Err(TlsError::Handshake("Handshake not established".to_string()));
                    }
                }
                TlsState::Server(conn) => {
                    if let Some(established) = conn.established() {
                        established.export_keying_material(&label_c, None, &mut buf).map_err(
                            |e| {
                                TlsError::KeyingMaterial(format!(
                                    "Failed to export keying material: {e}"
                                ))
                            },
                        )?;
                    } else {
                        return Err(TlsError::Handshake("Handshake not established".to_string()));
                    }
                }
                _ => return Err(TlsError::Handshake("Handshake not established".to_string())),
            };

            Ok(buf)
        }
    }

    struct ConnectionReader<Role> {
        inner: Arc<Mutex<TokioTlsConnection<Role>>>,
    }

    impl<Role> Clone for ConnectionReader<Role> {
        fn clone(&self) -> Self {
            Self { inner: self.inner.clone() }
        }
    }

    impl<Role> AsyncRead for ConnectionReader<Role> {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let mut lock = self.inner.lock().unwrap();
            Pin::new(&mut *lock).poll_read(cx, buf)
        }
    }

    impl<Role> super::KeyExporter for ConnectionReader<Role> {
        fn export_keying_material(&self, out_len: usize, label: &str) -> Result<Vec<u8>, TlsError> {
            let mut conn = self.inner.lock().unwrap();
            let mut buf = vec![0u8; out_len];
            let label_c =
                std::ffi::CString::new(label).map_err(|e| TlsError::Internal(e.to_string()))?;

            if let Some(established) = conn.established() {
                established.export_keying_material(&label_c, None, &mut buf).map_err(|e| {
                    TlsError::KeyingMaterial(format!("Failed to export keying material: {e}"))
                })?;
            } else {
                return Err(TlsError::Handshake("Handshake not established".to_string()));
            }
            Ok(buf)
        }
    }

    struct ConnectionWriter<Role> {
        inner: Arc<Mutex<TokioTlsConnection<Role>>>,
    }

    impl<Role> AsyncWrite for ConnectionWriter<Role> {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            let mut lock = self.inner.lock().unwrap();
            Pin::new(&mut *lock).poll_write(cx, buf)
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            let mut lock = self.inner.lock().unwrap();
            Pin::new(&mut *lock).poll_flush(cx)
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            let mut lock = self.inner.lock().unwrap();
            Pin::new(&mut *lock).poll_shutdown(cx)
        }
    }

    pub struct StreamTls {}

    impl StreamTls {
        pub async fn authenticate<S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static>(
            stream: S,
            auth_mode: AuthMode,
            is_client: bool,
        ) -> Result<
            (
                Box<dyn AsyncRead + Unpin + Send + 'static>,
                Box<dyn AsyncWrite + Unpin + Send + 'static>,
                Box<dyn super::KeyExporter + Send + Sync + 'static>,
            ),
            TlsError,
        > {
            let context = configure_bssl_context(&auth_mode)?;

            if is_client {
                let mut connection = {
                    let mut builder = context.new_client_connection();

                    if matches!(
                        auth_mode,
                        AuthMode::PreSharedKey { .. } | AuthMode::Unauthenticated
                    ) {
                        builder.with_certificate_verification_mode(
                            bssl_tls::credentials::CertificateVerificationMode::None,
                        );
                    }
                    builder.build()
                };

                connection
                    .in_handshake()
                    .unwrap()
                    .set_host("anonymous")
                    .map_err(|e| TlsError::Handshake(e.to_string()))?;
                connection.set_io(TokioIo(stream)).map_err(|e| TlsError::IoSetup(e.to_string()))?;
                connection
                    .async_handshake()
                    .await
                    .map_err(|e| TlsError::Handshake(e.to_string()))?;

                let tls_stream = TokioTlsConnection::new(connection);
                let shared_conn = Arc::new(Mutex::new(tls_stream));

                let reader = ConnectionReader { inner: shared_conn.clone() };
                let writer = ConnectionWriter { inner: shared_conn };

                Ok((Box::new(reader.clone()), Box::new(writer), Box::new(reader)))
            } else {
                let mut connection = {
                    let mut builder = context.new_server_connection();

                    if matches!(
                        auth_mode,
                        AuthMode::PreSharedKey { .. } | AuthMode::Unauthenticated
                    ) {
                        builder.with_certificate_verification_mode(
                            bssl_tls::credentials::CertificateVerificationMode::None,
                        );
                    }
                    builder.build()
                };

                connection.set_io(TokioIo(stream)).map_err(|e| TlsError::IoSetup(e.to_string()))?;
                connection
                    .async_handshake()
                    .await
                    .map_err(|e| TlsError::Handshake(e.to_string()))?;

                let tls_stream = TokioTlsConnection::new(connection);
                let shared_conn = Arc::new(Mutex::new(tls_stream));

                let reader = ConnectionReader { inner: shared_conn.clone() };
                let writer = ConnectionWriter { inner: shared_conn };

                Ok((Box::new(reader.clone()), Box::new(writer), Box::new(reader)))
            }
        }
    }

    fn configure_bssl_context(
        auth_mode: &AuthMode,
    ) -> Result<bssl_tls::context::TlsContext, TlsError> {
        let mut context_builder = TlsContextBuilder::new_tls();
        context_builder.with_min_protocol(Some(ProtocolVersion::Tls13)).map_err(|e| {
            TlsError::Configuration(format!("Failed to set min proto version: {e}"))
        })?;
        context_builder.with_max_protocol(Some(ProtocolVersion::Tls13)).map_err(|e| {
            TlsError::Configuration(format!("Failed to set max proto version: {e}"))
        })?;

        match auth_mode {
            AuthMode::Client(_) | AuthMode::Server(_) => {
                return Err(TlsError::NotImplemented(
                    "Asymmetric auth is not implemented yet".to_string(),
                ));
            }
            AuthMode::PreSharedKey { key_seed } => {
                let mut psk = [0u8; 32];
                HkdfSha256::derive_into(
                    key_seed,
                    bssl_crypto::hkdf::Salt::None,
                    b"D2DP_TLSPSK_Key",
                    &mut psk,
                )
                .map_err(|_| TlsError::Configuration("HKDF expand failed".to_string()))?;
                let mut identity = [0u8; 8];
                HkdfSha256::derive_into(
                    key_seed,
                    bssl_crypto::hkdf::Salt::None,
                    b"D2DP_TLSPSK_Label",
                    &mut identity,
                )
                .map_err(|_| TlsError::Configuration("HKDF expand failed".to_string()))?;

                let cred = TlsCredential::new_pre_shared_key(&psk, &identity, PskHash::Sha256, b"")
                    .map_err(|e| {
                        TlsError::Configuration(format!("Failed to create PSK credential: {e}"))
                    })?;

                context_builder.with_credential(cred).map_err(|e| {
                    TlsError::Configuration(format!("Failed to add PSK credential: {e}"))
                })?;
            }
            AuthMode::Unauthenticated => {
                let cred = TlsCredential::new_pre_shared_key(
                    DUMMY_PSK,
                    DUMMY_IDENTITY,
                    PskHash::Sha256,
                    b"",
                )
                .map_err(|e| {
                    TlsError::Configuration(format!("Failed to create dummy PSK credential: {e}"))
                })?;

                context_builder.with_credential(cred).map_err(|e| {
                    TlsError::Configuration(format!("Failed to add dummy PSK credential: {e}"))
                })?;
            }
        }
        Ok(context_builder.build())
    }
}

#[cfg(not(feature = "blaze"))]
mod fallback_impl {
    use crate::api::AuthMode;
    use thiserror::Error;
    use tokio::io::{AsyncRead, AsyncWrite};

    #[derive(Debug, Error)]
    #[error("TLS error: {0}")]
    pub struct TlsError(String);

    pub struct Tls {
        is_done: std::sync::atomic::AtomicBool,
    }

    impl Tls {
        pub fn new(_auth_mode: AuthMode, _is_client: bool) -> Result<Self, TlsError> {
            Ok(Self { is_done: std::sync::atomic::AtomicBool::new(true) })
        }
        pub fn step(&self) {}
        pub fn is_handshake_done(&self) -> bool {
            self.is_done.load(std::sync::atomic::Ordering::SeqCst)
        }
        pub fn has_error(&self) -> bool {
            false
        }
        pub fn get_error(&self) -> Option<String> {
            None
        }
        pub fn push_network_data(&self, _data: &[u8]) -> Result<(), TlsError> {
            Ok(())
        }
        pub fn pull_network_data(&self) -> Vec<u8> {
            vec![]
        }
        pub fn export_keying_material(
            &self,
            out_len: usize,
            _label: &str,
        ) -> Result<Vec<u8>, TlsError> {
            Ok(vec![0u8; out_len])
        }
    }

    pub struct FallbackKeyExporter {}

    impl super::KeyExporter for FallbackKeyExporter {
        fn export_keying_material(
            &self,
            out_len: usize,
            _label: &str,
        ) -> Result<Vec<u8>, TlsError> {
            Ok(vec![0u8; out_len])
        }
    }

    pub struct StreamTls {}

    impl StreamTls {
        pub async fn authenticate<S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static>(
            stream: S,
            _auth_mode: AuthMode,
            _is_client: bool,
        ) -> Result<
            (
                Box<dyn AsyncRead + Unpin + Send + 'static>,
                Box<dyn AsyncWrite + Unpin + Send + 'static>,
                Box<dyn super::KeyExporter + Send + Sync + 'static>,
            ),
            TlsError,
        > {
            let (r, w) = tokio::io::split(stream);
            Ok((Box::new(r), Box::new(w), Box::new(FallbackKeyExporter {})))
        }
    }
}
