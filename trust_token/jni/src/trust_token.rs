// Copyright 2025 Google LLC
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

//! JNI bindings for TrustToken from the trust_token crate.

use std::ffi::c_void;

use crypto_provider_default::CryptoProviderImpl;
use handle_map::{declare_handle_map, HandleLike};
use jni::objects::{JByteArray, JClass, JString};
use jni::signature::{JavaType, Primitive, ReturnType, TypeSignature};
use jni::sys::{jboolean, jint, jlong, JNI_FALSE, JNI_TRUE};
use jni::{JNIEnv, NativeMethod};
use pourover::desc::ClassDesc;
use pourover::exception::{illegal_argument_exception, try_throwable, ThrowableJniError};
use trust_token::{CertifiedClaims, ChallengeError};
use trust_token::{TrustToken, TrustTokenError};

use crate::trust_anchor::TrustAnchorHandle;
use crate::utils::*;

pub(crate) struct TrustTokenHandle {
    handle_id: u64,
}

jni_handle!(TrustTokenHandle);
declare_handle_map!(default_handle_map_dimensions(), TrustTokenHandle, TrustToken);

/// Creates a new TrustToken struct.
pub extern "system" fn native_init(
    mut env: JNIEnv,
    _class: JClass,
    trust_anchor_handle: jlong,
    encoded: JByteArray,
) -> jlong {
    try_throwable(&mut env, |env| {
        let trust_anchor_handle = trust_anchor_handle.into();
        let trust_anchor =
            TrustAnchorHandle::get(&trust_anchor_handle).map_err(adapt_handle_not_present_error)?;
        env.convert_byte_array(&encoded)
            .map_err(ThrowableJniError::from)
            .and_then(|encoded| {
                CertifiedClaims::from_encoded(encoded.as_slice()).map_err(|err| {
                    illegal_argument_exception(format!(
                        "failed to parse the encoded CertifiedClaims: {err:?}"
                    ))
                    .into()
                })
            })
            .and_then(|certified_claims| {
                TrustTokenHandle::try_allocate(|| {
                    TrustToken::from_certified_claims::<CryptoProviderImpl>(
                        &certified_claims,
                        &trust_anchor,
                    )
                    .map_err(|e| {
                        match e {
                            TrustTokenError::SignatureError(inner_err) => {
                                trust_token_invalid_signature_exception(format!(
                                    "the trust token is not signed correctly: {:?}",
                                    inner_err
                                ))
                            }
                            _ => {
                                illegal_argument_exception(format!("invalid trust token: {:?}", e))
                            }
                        }
                        .into()
                    })
                })
                .map_err(adapt_handle_map_try_allocate_error)
            })
            .map(|handle| handle.into())
    })
}

/// Returns the function to release a TrustToken struct.
pub extern "system" fn native_release(mut env: JNIEnv, _class: JClass, handle_id: jlong) {
    try_throwable(&mut env, |_| {
        let _ = TrustTokenHandle::deallocate(handle_id.into())
            .map_err(adapt_handle_not_present_error)?;
        Ok(())
    })
}

/// The binding for TrustToken::get_expiration_time_millis.
pub extern "system" fn native_get_expiration_time_millis(
    mut env: JNIEnv,
    _class: JClass,
    handle_id: jlong,
) -> jlong {
    try_throwable(&mut env, |_env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        Ok((token.expiration_time().0 as jlong) * 1000)
    })
}

/// The bindings for TrustToken::get_issued_at_millis
pub extern "system" fn native_get_issued_at_millis(
    mut env: JNIEnv,
    _class: JClass,
    handle_id: jlong,
) -> jlong {
    try_throwable(&mut env, |_env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        Ok((token.issued_at().0 as jlong) * 1000)
    })
}

/// The bindings for TrustToken::get_public_key
pub extern "system" fn native_get_public_key<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    handle_id: jlong,
) -> JByteArray<'local> {
    try_throwable(&mut env, |env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        env.byte_array_from_slice(token.public_key_bytes()).map_err(|err| err.into())
    })
}

/// The bindings for TrustToken::get_policy
pub extern "system" fn native_get_policy<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    handle_id: jlong,
) -> jint {
    try_throwable(&mut env, |_env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        Ok(token.policy() as i32)
    })
}

/// The bindings for TrustToken::get_calling_package_name
pub extern "system" fn native_get_calling_package_name<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    handle_id: jlong,
) -> JString<'local> {
    try_throwable(&mut env, |env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        Ok(env.new_string(token.calling_package_name())?)
    })
}

/// The bindings for TrustToken::verify_challenge
pub extern "system" fn native_verify_challenge<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    handle_id: jlong,
    challenge: JByteArray,
    remote_response: JByteArray,
) -> jboolean {
    try_throwable(&mut env, |env| {
        let handle_id = handle_id.into();
        let token = TrustTokenHandle::get(&handle_id).map_err(adapt_handle_not_present_error)?;
        let challenge = env.convert_byte_array(&challenge).map_err(ThrowableJniError::from)?;
        let remote_response =
            env.convert_byte_array(&remote_response).map_err(ThrowableJniError::from)?;
        match token.verify_challenge::<CryptoProviderImpl>(&challenge, &remote_response) {
            Ok(_) => Ok(JNI_TRUE),
            Err(err) => match err {
                ChallengeError::InvalidKey(e) => {
                    Err(illegal_argument_exception(e.to_string()).into())
                }
                ChallengeError::WrongResponse => Ok(JNI_FALSE),
            },
        }
    })
}

pub(crate) fn register_native_methods(env: &mut JNIEnv) -> Result<(), jni::errors::Error> {
    let class = ClassDesc::new("com/google/android/security/trusttoken/TrustToken");
    let methods: &[NativeMethod] = &[
        NativeMethod {
            name: "native_init".into(),
            sig: TypeSignature {
                args: vec![
                    JavaType::Primitive(Primitive::Long),
                    JavaType::Array(Box::new(JavaType::Primitive(Primitive::Byte))),
                ],
                ret: ReturnType::Primitive(Primitive::Long),
            }
            .to_string()
            .into(),
            fn_ptr: native_init as *mut c_void,
        },
        NativeMethod {
            name: "native_release".into(),
            sig: TypeSignature {
                args: vec![JavaType::Primitive(Primitive::Long)],
                ret: ReturnType::Primitive(Primitive::Void),
            }
            .to_string()
            .into(),
            fn_ptr: native_release as *mut c_void,
        },
        NativeMethod {
            name: "native_get_expiration_time_millis".into(),
            sig: TypeSignature {
                args: vec![JavaType::Primitive(Primitive::Long)],
                ret: ReturnType::Primitive(Primitive::Long),
            }
            .to_string()
            .into(),
            fn_ptr: native_get_expiration_time_millis as *mut c_void,
        },
        NativeMethod {
            name: "native_get_issued_at_millis".into(),
            sig: TypeSignature {
                args: vec![JavaType::Primitive(Primitive::Long)],
                ret: ReturnType::Primitive(Primitive::Long),
            }
            .to_string()
            .into(),
            fn_ptr: native_get_issued_at_millis as *mut c_void,
        },
        NativeMethod {
            name: "native_get_public_key".into(),
            sig: format!(
                "{}{}",
                TypeSignature {
                    args: vec![JavaType::Primitive(Primitive::Long)],
                    ret: ReturnType::Array,
                },
                Primitive::Byte
            )
            .into(),
            fn_ptr: native_get_public_key as *mut c_void,
        },
        NativeMethod {
            name: "native_get_policy".into(),
            sig: TypeSignature {
                args: vec![JavaType::Primitive(Primitive::Long)],
                ret: ReturnType::Primitive(Primitive::Int),
            }
            .to_string()
            .into(),
            fn_ptr: native_get_policy as *mut c_void,
        },
        NativeMethod {
            name: "native_get_calling_package_name".into(),
            // TypeSignature doesn't support specify the object type in the return type.
            sig: "(J)Ljava/lang/String;".into(),
            fn_ptr: native_get_calling_package_name as *mut c_void,
        },
        NativeMethod {
            name: "native_verify_challenge".into(),
            sig: TypeSignature {
                args: vec![
                    JavaType::Primitive(Primitive::Long),
                    JavaType::Array(Box::new(JavaType::Primitive(Primitive::Byte))),
                    JavaType::Array(Box::new(JavaType::Primitive(Primitive::Byte))),
                ],
                ret: ReturnType::Primitive(Primitive::Boolean),
            }
            .to_string()
            .into(),
            fn_ptr: native_verify_challenge as *mut c_void,
        },
    ];
    env.register_native_methods(&class, methods)
}
