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

//! JNI bindings to create TrustToken keys in batch.

use std::ffi::c_void;

use coset::{iana, CborSerializable, CoseEncrypt0, CoseEncrypt0Builder, CoseKey, HeaderBuilder};
use crypto_provider::{
    aead::{Aead, AeadInit},
    aes::Aes256Key,
    ed25519::RawPrivateKeyPermit,
    CryptoProvider, CryptoRng,
};
use crypto_provider_default::CryptoProviderImpl;
use jni::{
    objects::{JByteArray, JClass, JList, JObject},
    signature::{JavaType, Primitive, ReturnType, TypeSignature},
    sys::{jboolean, jint},
    JNIEnv, NativeMethod,
};
use pourover::{
    desc::ClassDesc,
    exception::{
        illegal_argument_exception, illegal_state_exception, try_throwable, ThrowableJniError,
    },
};

use trust_token::{generate_key, PrivateKey, PublicKey};

type Aes256Gcm = <CryptoProviderImpl as CryptoProvider>::Aes256Gcm;

fn to_wrapping_key<'a>(
    env: &mut JNIEnv<'a>,
    bytes: &JByteArray,
) -> Result<Aes256Gcm, ThrowableJniError<'a>> {
    let bytes = env.convert_byte_array(bytes)?;
    Aes256Key::try_from(bytes.as_slice())
        .map(|key| Aes256Gcm::new(&key))
        .map_err(|e| illegal_argument_exception(format!("invalid wrapping key: {:?}", e)).into())
}

pub extern "system" fn native_batch_generate_and_wrap_keys<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    wrapping_key_bytes: JByteArray<'local>,
    num: jint,
    public_keys: JObject<'local>,
    private_keys: JObject<'local>,
) -> () {
    try_throwable(&mut env, |env| {
        let public_keys = JList::from_env(env, &public_keys)?;
        let private_keys = JList::from_env(env, &private_keys)?;
        let wrapping_key = to_wrapping_key(env, &wrapping_key_bytes)?;
        let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
        let mut nonce: [u8; 12] = [0; 12];
        for _i in 0..num {
            let (public_key, private_key) = generate_key::<CryptoProviderImpl>();
            let public_key_bytes = CoseKey::from(public_key).to_vec().map_err(|e| {
                illegal_state_exception(format!("failed to encode the public key in Cose: {:?}", e))
            })?;
            let mut private_key_bytes = private_key.to_bytes();
            rng.fill(&mut nonce);
            let wrapped_private_key_bytes = wrapping_key
                .encrypt(&mut private_key_bytes, &public_key_bytes, &nonce)
                .map_err(|e| illegal_state_exception(format!("failed to wrap the key: {:?}", e)))
                .and_then(|key| {
                    let header = HeaderBuilder::new()
                        .algorithm(iana::Algorithm::A256GCM)
                        .iv(nonce.to_vec())
                        .build();
                    CoseEncrypt0Builder::new()
                        .ciphertext(key)
                        .unprotected(header)
                        .build()
                        .to_vec()
                        .map_err(|e| {
                            illegal_state_exception(format!(
                                "failed to encode the wrapped key: {:?}",
                                e
                            ))
                        })
                })?;
            public_keys.add(env, &env.byte_array_from_slice(&public_key_bytes)?.into())?;
            private_keys
                .add(env, &env.byte_array_from_slice(&wrapped_private_key_bytes)?.into())?;
        }
        Ok(())
    })
}

pub extern "system" fn native_sign_challenge<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    wrapping_key_bytes: JByteArray<'local>,
    public_key_bytes: JByteArray<'local>,
    private_key_bytes: JByteArray<'local>,
    challenge: JByteArray<'local>,
) -> JByteArray<'local> {
    try_throwable(&mut env, |env| {
        let wrapping_key = to_wrapping_key(env, &wrapping_key_bytes)?;
        let public_key_bytes = env.convert_byte_array(public_key_bytes)?;
        let private_key_bytes = env.convert_byte_array(private_key_bytes)?;
        let private_key = CoseEncrypt0::from_slice(&private_key_bytes)
            .map_err(|e| {
                illegal_argument_exception(format!("failed to parse the wrapped key: {:?}", e))
            })
            .and_then(|encrypt0| {
                if let Some(coset::Algorithm::Assigned(alg)) = encrypt0.unprotected.alg {
                    if alg != iana::Algorithm::A256GCM {
                        return Err(illegal_argument_exception(format!(
                            "invalid wrapping algorithm, got {:?}, want AES-256-GCM",
                            alg
                        )));
                    }
                } else {
                    return Err(illegal_argument_exception("missing algorithm in the wrapped key"));
                }
                let nonce = encrypt0
                    .unprotected
                    .iv
                    .as_slice()
                    .try_into()
                    .map_err(|_| illegal_argument_exception(format!("invalid nonce length")))?;
                let Some(wrapped_key) = encrypt0.ciphertext else {
                    return Err(illegal_argument_exception("invalid wrapped key"));
                };
                let key_bytes = wrapping_key
                    .decrypt(wrapped_key.as_slice(), &public_key_bytes, nonce)
                    .map_err(|e| {
                        illegal_argument_exception(format!("failed to unwrap key: {:?}", e))
                    })?;
                PrivateKey::from_bytes(&key_bytes, &RawPrivateKeyPermit::default())
                    .map_err(|e| illegal_argument_exception(format!("invalid key: {:?}", e)))
            })?;
        let challenge = env.convert_byte_array(challenge)?;
        let response = private_key.sign::<CryptoProviderImpl>(&challenge);
        env.byte_array_from_slice(&response).map_err(ThrowableJniError::from)
    })
}

pub extern "system" fn native_verify_challenge<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass,
    public_key_bytes: JByteArray<'local>,
    challenge: JByteArray<'local>,
    response: JByteArray<'local>,
) -> jboolean {
    try_throwable(&mut env, |env| {
        let public_key_bytes = env.convert_byte_array(public_key_bytes)?;
        let challenge = env.convert_byte_array(challenge)?;
        let response = env.convert_byte_array(response)?;
        let public_key = CoseKey::from_slice(&public_key_bytes)
            .map_err(|e| {
                illegal_argument_exception(format!("failed to parse the public key: {:?}", e))
            })
            .and_then(|cose_key| {
                PublicKey::from_cose_key::<CryptoProviderImpl>(&cose_key).map_err(|e| {
                    illegal_argument_exception(format!("failed to parse the public key: {:?}", e))
                })
            })?;
        Ok(public_key.verify::<CryptoProviderImpl>(&challenge, &response).is_ok() as jboolean)
    })
}

pub(crate) fn register_native_methods(env: &mut JNIEnv) -> Result<(), jni::errors::Error> {
    let class = ClassDesc::new("com/google/android/security/trusttoken/TrustTokenKey");
    let methods: &[NativeMethod] = &[
        NativeMethod {
            name: "native_batch_generate_and_wrap_keys".into(),
            sig: TypeSignature {
                args: vec![
                    JavaType::Array(Box::new(JavaType::Primitive(Primitive::Byte))),
                    JavaType::Primitive(Primitive::Int),
                    JavaType::Object(String::from("java/util/List")),
                    JavaType::Object(String::from("java/util/List")),
                ],
                ret: ReturnType::Primitive(Primitive::Boolean),
            }
            .to_string()
            .into(),
            fn_ptr: native_batch_generate_and_wrap_keys as *mut c_void,
        },
        NativeMethod {
            name: "native_sign_challenge".into(),
            // TypeSignature doesn't support specify the element type of array in the return type.
            sig: "([B[B[B[B)[B".into(),
            fn_ptr: native_sign_challenge as *mut c_void,
        },
        NativeMethod {
            name: "native_verify_challenge".into(),
            sig: TypeSignature {
                args: vec![
                    JavaType::Array(Box::new(JavaType::Primitive(Primitive::Byte))),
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
