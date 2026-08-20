// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! BoringSSL adaptations and FFI bridging for Unified Protocol.
//!
//! **Interim Notice**: Fulfills missing FFI requirements for the **Unified Protocol Core TLS
//! Authentication Specification** that are not yet natively exposed by `bssl-tls`, including:
//!
//! - **CA Stack Marshaling & Extraction**: Constructs and queries Certificate Authority lists
//!   (`SSL_set0_CA_names`, `SSL_set0_client_CAs`, and `SSL_get0_server_requested_CAs`) using
//!   RAII domain wrappers (`CaBuffer`, `CaNamesStack`) over opaque `CRYPTO_BUFFER` stacks.
//! - **Hardware-Bound Private Key Hooks**: Implements custom FFI signing vtables
//!   (`SSL_PRIVATE_KEY_METHOD` and `SSL_set_private_key_method`) allowing delegate traits to sign
//!   handshake transcripts without extracting raw private keys from device hardware.
//! - **Custom RPK Credential Builders (`UpTlsCredential`)**: Bridges SPKI DER public keys into
//!   safe RAII BoringSSL credentials (`UpTlsCredential`) configured for custom hardware signing
//!   via `d2i_PUBKEY` and `SSL_CREDENTIAL_new_raw_public_key_custom`.
//! - **Connection Credential Binding**: Attaches connection-level credentials
//!   (`SSL_add1_credential`) using `UpTlsCredential`.
//! - **State & Reference Bridging (`UpTlsConnectionRef`)**: Translates between `bssl-tls`
//!   handles (`TlsConnection`, `VerifyCertificateContext`) and C pointers, while managing
//!   connection `ex_data` indices with custom FFI destructors to prevent leaks.
//!
//! Will be migrated to `bssl-tls` when natively supported.

use crate::{ClientConnectionAuthSession, Http3Error, ServerConnectionAuthSession};
use bssl_tls::credentials::VerifyCertificateContext;
use core::{
    ffi::{c_int, c_long, c_void},
    marker::PhantomData,
    ptr::NonNull,
    slice,
};
use std::sync::Arc;

/// An RAII domain wrapper around BoringSSL's reference-counted `CRYPTO_BUFFER`.
struct CaBuffer(NonNull<bssl_sys::CRYPTO_BUFFER>);

impl CaBuffer {
    /// Creates a new `CRYPTO_BUFFER` containing a copy of the slice `buf`.
    fn new(buf: &[u8]) -> Result<Self, Http3Error> {
        let (ptr_val, len_val) =
            if buf.is_empty() { (core::ptr::null(), 0) } else { (buf.as_ptr(), buf.len()) };
        // SAFETY:
        // - `ptr_val` is either null (when `buf` is empty) or points to a valid, initialized block
        //   of memory of size `len_val` (borrowed from `buf`).
        // - `CRYPTO_BUFFER_new` copies `len_val` bytes from `ptr_val` into a newly allocated
        //   reference-counted buffer.
        let ptr = unsafe { bssl_sys::CRYPTO_BUFFER_new(ptr_val, len_val, core::ptr::null_mut()) };
        NonNull::new(ptr)
            .map(CaBuffer)
            .ok_or_else(|| Http3Error::InternalError("CRYPTO_BUFFER_new failed".to_string()))
    }

    /// Consumes the RAII wrapper, returning the raw non-null C pointer for exact BoringSSL STACK
    /// transfer.
    fn into_raw(self) -> *mut bssl_sys::CRYPTO_BUFFER {
        let ptr = self.0.as_ptr();
        core::mem::forget(self);
        ptr
    }
}

impl Drop for CaBuffer {
    fn drop(&mut self) {
        // SAFETY:
        // - `self.0` is verified to be a live, valid pointer to `CRYPTO_BUFFER` owned by this
        //   wrapper.
        // - RAII ensures this destructor is called exactly once when the wrapper goes out of scope.
        unsafe {
            bssl_sys::CRYPTO_BUFFER_free(self.0.as_ptr());
        }
    }
}

/// An RAII domain stack wrapping BoringSSL's `STACK_OF(CRYPTO_BUFFER)` execution arenas.
struct CaNamesStack(NonNull<bssl_sys::stack_st_CRYPTO_BUFFER>);

impl CaNamesStack {
    /// Instantiates a fresh, empty BoringSSL ASN.1 STACK structure.
    fn new() -> Result<Self, Http3Error> {
        // SAFETY: `sk_CRYPTO_BUFFER_new_null` allocates a new empty stack.
        let ptr = unsafe { bssl_sys::sk_CRYPTO_BUFFER_new_null() };
        NonNull::new(ptr).map(CaNamesStack).ok_or_else(|| {
            Http3Error::InternalError("sk_CRYPTO_BUFFER_new_null failed".to_string())
        })
    }

    /// Appends an owned `CaBuffer` item onto the BoringSSL ASN.1 active stack.
    fn push(&mut self, buf: CaBuffer) {
        // SAFETY:
        // - `self.0` is verified to be a live, valid stack pointer.
        // - The stack takes ownership of the moved `CRYPTO_BUFFER` raw pointer from
        //   `buf.into_raw()`.
        unsafe {
            bssl_sys::sk_CRYPTO_BUFFER_push(self.0.as_ptr(), buf.into_raw());
        }
    }

    /// Consumes the RAII stack wrapper, returning the raw C pointer for transfer to active
    /// BoringSSL connection handles.
    fn into_raw(self) -> *mut bssl_sys::stack_st_CRYPTO_BUFFER {
        let ptr = self.0.as_ptr();
        core::mem::forget(self);
        ptr
    }
}

impl Drop for CaNamesStack {
    fn drop(&mut self) {
        // SAFETY:
        // - `self.0` is verified to be a live, valid stack pointer.
        // - `sk_CRYPTO_BUFFER_pop_free` releases the stack and all owned buffers.
        // - `CRYPTO_BUFFER_free` is a valid destructor function for elements of the stack.
        unsafe {
            bssl_sys::sk_CRYPTO_BUFFER_pop_free(
                self.0.as_ptr(),
                Some(core::mem::transmute(
                    bssl_sys::CRYPTO_BUFFER_free
                        as unsafe extern "C" fn(*mut bssl_sys::CRYPTO_BUFFER),
                )),
            );
        }
    }
}

pub(crate) enum ConnectionSigningState {
    Client(Arc<dyn ClientConnectionAuthSession>),
    Server(Arc<dyn ServerConnectionAuthSession>),
}

// TODO: Delete and switch to `bssl-tls`'s `PrivateKeyDelegate` when feasible.
/// Singleton registration index securing connection-specific signing state inside BoringSSL.
static CONN_SIGNING_STATE_INDEX: std::sync::LazyLock<c_int> = std::sync::LazyLock::new(|| {
    // SAFETY:
    // - `SSL_get_ex_new_index` registers a new `ex_data` index for `SSL` connection state.
    // - The callback `signing_state_free_cb` is a valid FFI callback that frees the stored
    //   `ConnectionSigningState` when the `SSL` object is destroyed.
    // - Only `Box<ConnectionSigningState>` values are stored at this index to prevent
    //   undefined behavior when the free callback is executed.
    unsafe {
        bssl_sys::SSL_get_ex_new_index(
            0,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            None,
            Some(signing_state_free_cb),
        )
    }
});

// TODO: Delete and switch to `bssl-tls`'s `PrivateKeyDelegate` when feasible.
/// FFI destructor executed automatically by BoringSSL when an `SSL` connection is freed.
///
/// # Safety
/// - `ptr` must be either null or a pointer to a `ConnectionSigningState` allocated via
///   `Box::into_raw(Box::new(...))`.
/// - The caller must guarantee that this function is only executed once per pointer to prevent
///   double-free. (BoringSSL guarantees this when freeing `ex_data`).
unsafe extern "C" fn signing_state_free_cb(
    _parent: *mut c_void,
    ptr: *mut c_void,
    _ad: *mut bssl_sys::CRYPTO_EX_DATA,
    _idx: c_int,
    _argl: c_long,
    _argp: *mut c_void,
) {
    if !ptr.is_null() {
        // SAFETY:
        // - `ptr` is verified to be non-null.
        // - Based on the function preconditions, `ptr` was originally created via `Box::into_raw`
        //   of a `ConnectionSigningState` box, making `Box::from_raw` safe.
        // - Reconstructing the box allows it to be dropped, freeing the Rust-allocated memory.
        let _ = Box::from_raw(ptr as *mut ConnectionSigningState);
    }
}

// TODO: Delete and switch to `bssl-tls`'s `PrivateKeyDelegate` when feasible.
/// Custom private key signing callback for BoringSSL.
///
/// # Safety
/// - `ssl` must be a valid, live `SSL` connection pointer.
/// - `in_data` must point to a valid memory block of at least `in_len` bytes.
/// - If `out` is non-null, it must point to a writable buffer of at least `max_out` bytes.
/// - If `out_len` is non-null, it must point to a valid, writable `usize`.
unsafe extern "C" fn custom_pkey_sign(
    ssl: *mut bssl_sys::SSL,
    out: *mut u8,
    out_len: *mut usize,
    max_out: usize,
    sig_alg: u16,
    in_data: *const u8,
    in_len: usize,
) -> bssl_sys::ssl_private_key_result_t {
    // SAFETY:
    // - `ssl` is guaranteed by the caller (BoringSSL) to be a valid, live `SSL` pointer.
    // - `*CONN_SIGNING_STATE_INDEX` is a valid, globally initialized ex_data index.
    let ptr = unsafe { bssl_sys::SSL_get_ex_data(ssl, *CONN_SIGNING_STATE_INDEX) };
    if ptr.is_null() {
        return bssl_sys::ssl_private_key_result_t_ssl_private_key_failure;
    }

    // SAFETY:
    // - `ptr` is verified to be non-null.
    // - Only valid `ConnectionSigningState` pointers created via `Box::into_raw` are registered
    //   at `CONN_SIGNING_STATE_INDEX`.
    // - The connection is still alive, so the memory at `ptr` has not been freed.
    let state = unsafe { &*(ptr as *const ConnectionSigningState) };

    // SAFETY:
    // - `in_data` points to a live contiguous byte buffer of length `in_len`.
    let transcript = unsafe { slice::from_raw_parts(in_data, in_len) };

    let sig_res = match state {
        ConnectionSigningState::Client(session) => {
            session.sign_certificate_verify(sig_alg, transcript)
        }
        ConnectionSigningState::Server(session) => {
            session.sign_certificate_verify(sig_alg, transcript)
        }
    };

    match sig_res {
        Ok(sig) if sig.len() <= max_out && !out.is_null() && !out_len.is_null() => {
            // SAFETY:
            // - `out` is verified to be non-null and is guaranteed to point to a writable
            //   buffer of size `max_out` >= `sig.len()`.
            // - `out_len` is verified to be non-null and points to a writable `usize`.
            // - `sig.as_ptr()` points to the valid signature bytes.
            unsafe {
                core::ptr::copy_nonoverlapping(sig.as_ptr(), out, sig.len());
                *out_len = sig.len();
            }
            bssl_sys::ssl_private_key_result_t_ssl_private_key_success
        }
        _ => bssl_sys::ssl_private_key_result_t_ssl_private_key_failure,
    }
}

// TODO: Delete and switch to `bssl-tls`'s `PrivateKeyDelegate` when feasible.
extern "C" fn custom_pkey_complete(
    _ssl: *mut bssl_sys::SSL,
    _out: *mut u8,
    _out_len: *mut usize,
    _max_out: usize,
) -> bssl_sys::ssl_private_key_result_t {
    bssl_sys::ssl_private_key_result_t_ssl_private_key_success
}

// TODO: Delete and switch to `bssl-tls`'s `PrivateKeyDelegate` when feasible.
static UP_PRIVATE_KEY_METHOD: bssl_sys::ssl_private_key_method_st =
    bssl_sys::ssl_private_key_method_st {
        sign: Some(custom_pkey_sign),
        decrypt: None,
        complete: Some(custom_pkey_complete),
    };

// TODO: Delete and switch to `bssl-tls` APIs when feasible.
/// RAII wrapper for BoringSSL's SSL_CREDENTIAL, used for client-side dynamic RPK configuration
/// where bssl-tls does not provide a connection-level add_credential during the verifi certificate
/// callback.
pub struct UpTlsCredential(pub(crate) core::ptr::NonNull<bssl_sys::SSL_CREDENTIAL>);

impl Drop for UpTlsCredential {
    fn drop(&mut self) {
        // SAFETY: `self.0` is still valid at dropping.
        unsafe {
            bssl_sys::SSL_CREDENTIAL_free(self.0.as_ptr());
        }
    }
}

// TODO: Delete this function and switch to `bssl-tls` APIs when feasible.
/// Constructs a `UpTlsCredential` RPK handle configured for custom hardware private key signing.
///
/// **Why `SSL_CREDENTIAL_new_raw_public_key_custom` over standard `TlsCredentialBuilder`**:
/// 1. **Spec Hardware Key Mandate**: According to specification Section 4.1 item 3
///    (`private_key_handle`), *"The private key SHOULD be bound to device hardware and not accessed
///    directly by a protocol implementation."* In secure production environments (such as Android
///    Keystore, ChromeOS TPM, or Secure Element), private keys cannot be extracted or exported as
///    raw PEM/DER bytes in software memory.
/// 2. **BoringSSL API Constraints**: Passing an opaque string alias or hardware handle slice
///    directly into software private key parsing APIs like `PrivateKey::from_pem` or standard
///    `TlsCredentialBuilder::new_raw_public_key` will fail at runtime because those functions
///    expect valid ASN.1/DER/PEM software key structures.
pub fn create_custom_rpk_up_credential(spki_der: &[u8]) -> Result<UpTlsCredential, Http3Error> {
    if spki_der.is_empty() {
        return Err(Http3Error::InternalError("SPKI DER is empty".to_string()));
    }
    let mut ptr = spki_der.as_ptr();
    // SAFETY:
    // - `spki_der` is verified to be non-empty, so `ptr` is a valid pointer to a buffer of
    //   length `spki_der.len()`.
    // - `d2i_PUBKEY` reads at most `spki_der.len()` bytes from `ptr`.
    let evp =
        unsafe { bssl_sys::d2i_PUBKEY(core::ptr::null_mut(), &mut ptr, spki_der.len() as c_long) };
    if evp.is_null() {
        return Err(Http3Error::InternalError("Failed to parse SPKI DER".to_string()));
    }
    // SAFETY:
    // - `evp` is a valid, live `EVP_PKEY` pointer.
    // - `UP_PRIVATE_KEY_METHOD` is a static callback vtable with valid function pointers.
    let cred_ptr =
        unsafe { bssl_sys::SSL_CREDENTIAL_new_raw_public_key_custom(evp, &UP_PRIVATE_KEY_METHOD) };
    // SAFETY: `evp` was allocated by `d2i_PUBKEY` and is freed here. The credential wraps and
    // increments the reference count of the public key, so it remains valid.
    unsafe {
        bssl_sys::EVP_PKEY_free(evp);
    }
    if cred_ptr.is_null() {
        return Err(Http3Error::InternalError("Failed to build custom RPK credential".to_string()));
    }
    let non_null = core::ptr::NonNull::new(cred_ptr)
        .ok_or_else(|| Http3Error::InternalError("Null credential pointer".to_string()))?;
    Ok(UpTlsCredential(non_null))
}

// TODO: Delete `UpTlsConnectionRef` and switch to `bssl-tls` APIs when feasible.
/// Unified, non-owning C-pointer reference proxy for both outgoing Client sessions and early
/// incoming Server callbacks.
///
/// **Why `UpTlsConnectionRef` is Necessary**:
/// Wraps and unifies external `bssl-tls` connection handles, allowing higher protocol layers
/// (`bssl.rs`) to operate uniformly on a single reference API that directly manages fundamental
/// wire extensions and cryptographic bounds.
pub struct UpTlsConnectionRef<'a> {
    ssl: *mut bssl_sys::SSL,
    _p: PhantomData<&'a ()>,
}

impl<'a> UpTlsConnectionRef<'a> {
    /// Constructs a `UpTlsConnectionRef` from a live `TlsConnection`.
    pub fn from_tls_connection<R, M>(
        conn: &'a mut bssl_tls::connection::TlsConnection<R, M>,
    ) -> Self {
        // SAFETY:
        // - The lifetime `'a` of the returned `UpTlsConnectionRef` is bound to the lifetime of
        //   the `conn` borrow, ensuring `conn` outlives the returned raw pointer.
        // - The raw pointer is only used with the BoringSSL library this crate is linked to.
        let ssl = unsafe { conn.as_mut_ptr() };
        Self { ssl, _p: PhantomData }
    }

    /// Constructs a `UpTlsConnectionRef` from a `VerifyCertificateContext`.
    pub fn from_verify_certificate_context(ctx: &'a VerifyCertificateContext) -> Self {
        // SAFETY:
        // - `VerifyCertificateContext` is a `#[repr(transparent)]` newtype wrapper around
        //   `NonNull<bssl_sys::SSL>`.
        let ssl_ptr: *mut bssl_sys::SSL = unsafe { core::mem::transmute_copy(ctx) };
        Self { ssl: ssl_ptr, _p: PhantomData }
    }

    /// Constructs a `UpTlsConnectionRef` from a `ClientHello`.
    pub(crate) fn from_client_hello<'b, M>(
        ch: &'a mut bssl_tls::credentials::early_callback::ClientHello<'b, M>,
    ) -> Self {
        let conn_in_handshake = ch.connection_mut();

        // SAFETY:
        // - `TlsConnectionInHandshake` is a `#[repr(transparent)]` newtype wrapper around
        //   `&mut TlsConnection`.
        let conn_ref: &mut bssl_tls::connection::TlsConnection<bssl_tls::connection::Server, M> =
            unsafe { core::mem::transmute(conn_in_handshake) };

        // SAFETY:
        // - `conn_ref` is a valid reference to `TlsConnection`.
        let ssl = unsafe { conn_ref.as_mut_ptr() };

        Self { ssl, _p: PhantomData }
    }

    /// Registers the custom private key signing method on the active connection.
    pub(crate) fn set_private_key_method(&mut self, state: ConnectionSigningState) {
        let boxed = Box::new(state);
        let ptr = Box::into_raw(boxed);
        let idx = *CONN_SIGNING_STATE_INDEX;

        // SAFETY:
        // - `self.ssl` is guaranteed to be a live, valid `SSL` pointer by the invariants of
        //   `UpTlsConnectionRef`.
        // - `idx` is a valid globally initialized ex_data index.
        let old_ptr = unsafe { bssl_sys::SSL_get_ex_data(self.ssl, idx) };

        if !old_ptr.is_null() {
            // SAFETY:
            // - `old_ptr` was previously allocated via `Box::into_raw` and stored at `idx`.
            // - Reclaiming it here prevents memory leaks.
            let _ = unsafe { Box::from_raw(old_ptr as *mut ConnectionSigningState) };
        }

        // SAFETY:
        // - `self.ssl` is a live, valid `SSL` pointer.
        // - `ptr` is a valid pointer to a `ConnectionSigningState` box.
        // - Ownership of `ptr` is transferred to BoringSSL's ex_data.
        unsafe {
            bssl_sys::SSL_set_ex_data(self.ssl, idx, ptr as *mut c_void);
        }

        // SAFETY:
        // - `self.ssl` is a live, valid `SSL` pointer.
        // - `UP_PRIVATE_KEY_METHOD` is a static callback vtable with valid function pointers.
        unsafe {
            bssl_sys::SSL_set_private_key_method(self.ssl, &UP_PRIVATE_KEY_METHOD);
        }
    }

    /// Sets client Certificate Authority (CA) DNs to the `ClientHello`'s `certificate_authorities`
    /// extension.
    pub fn set_client_hello_ca_names(&mut self, names: &[&[u8]]) -> Result<&mut Self, Http3Error> {
        let mut stack = CaNamesStack::new()?;
        for &name in names {
            stack.push(CaBuffer::new(name)?);
        }
        // SAFETY:
        // - `self.ssl` is guaranteed to be a live, valid `SSL` pointer by the invariants of
        //   `UpTlsConnectionRef`.
        // - `stack.into_raw()` returns a valid, non-null pointer to a newly allocated
        //   `stack_st_CRYPTO_BUFFER`.
        // - `SSL_set0_CA_names` takes ownership of the stack. The `stack` is consumed via
        //   `into_raw` (which forgets the RAII wrapper) to prevent it from being freed by Rust.
        unsafe {
            bssl_sys::SSL_set0_CA_names(self.ssl, stack.into_raw());
        }
        Ok(self)
    }

    /// Sets return Certificate Authority (CA) DNs to the outgoing Server `CertificateRequest`
    /// flight.
    pub fn set_certificate_request_ca_names(
        &mut self,
        names: &[&[u8]],
    ) -> Result<&mut Self, Http3Error> {
        let mut stack = CaNamesStack::new()?;
        for &name in names {
            stack.push(CaBuffer::new(name)?);
        }
        // SAFETY:
        // - `self.ssl` is guaranteed to be a live, valid `SSL` pointer by the invariants of
        //   `UpTlsConnectionRef`.
        // - `stack.into_raw()` returns a valid, non-null pointer to a newly allocated
        //   `stack_st_CRYPTO_BUFFER`.
        // - `SSL_set0_client_CAs` takes ownership of the stack. The `stack` is consumed via
        //   `into_raw` (which forgets the RAII wrapper) to prevent it from being freed by Rust.
        unsafe {
            bssl_sys::SSL_set0_client_CAs(self.ssl, stack.into_raw());
        }
        Ok(self)
    }

    /// Attaches a cryptographic credential directly onto the SSL connection reference.
    pub fn add_credential(&mut self, cred: &UpTlsCredential) -> Result<&mut Self, Http3Error> {
        // SAFETY:
        // - `self.ssl` is guaranteed to be a valid, live BoringSSL connection pointer.
        // - `cred.0` is a valid, live `SSL_CREDENTIAL` pointer.
        let ret = unsafe { bssl_sys::SSL_add1_credential(self.ssl, cred.0.as_ptr()) };
        if ret != 1 {
            return Err(Http3Error::InternalError("SSL_add1_credential failed".to_string()));
        }
        Ok(self)
    }

    /// Extracts the list of server-requested CAs from the connection.
    pub fn get_server_requested_ca_list(&self) -> Option<Vec<Vec<u8>>> {
        // SAFETY:
        // - `self.ssl` is guaranteed to be a live, valid `SSL` pointer by the invariants of
        //   `UpTlsConnectionRef`.
        let stack = unsafe { bssl_sys::SSL_get0_server_requested_CAs(self.ssl) };
        if stack.is_null() {
            return None;
        }

        // SAFETY: `stack` is verified to be non-null and is owned by the connection.
        let num = unsafe { bssl_sys::sk_CRYPTO_BUFFER_num(stack) };
        let mut cas = Vec::with_capacity(num);
        for i in 0..num {
            // SAFETY:
            // - `stack` is verified to be non-null.
            // - `i` is within bounds [0, num).
            let buf = unsafe { bssl_sys::sk_CRYPTO_BUFFER_value(stack, i) };
            if !buf.is_null() {
                // SAFETY:
                // - `buf` is verified to be non-null.
                // - The retrieved `data` pointer is valid for `len` bytes as guaranteed by
                //   `CRYPTO_BUFFER` invariants.
                // - The constructed slice does not outlive `buf` and is only used to copy bytes.
                let bytes = unsafe {
                    let data = bssl_sys::CRYPTO_BUFFER_data(buf);
                    let len = bssl_sys::CRYPTO_BUFFER_len(buf);
                    slice::from_raw_parts(data, len)
                };
                cas.push(bytes.to_vec());
            }
        }
        Some(cas)
    }
}
