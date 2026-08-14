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

//! JNI bindings for TrustAnchor from the trust_token crate.

use std::ffi::c_void;

use coset::{CborSerializable, CoseKey, CoseKeySet};
use crypto_provider_default::CryptoProviderImpl;
use handle_map::{declare_handle_map, HandleLike};
use jni::objects::{JClass, JList, JObject};
use jni::signature::{JavaType, Primitive, ReturnType, TypeSignature};
use jni::sys::jlong;
use jni::{JNIEnv, NativeMethod};
use pourover::desc::ClassDesc;
use pourover::exception::{illegal_argument_exception, try_throwable};
use trust_token::TrustAnchor;

use crate::utils::*;

pub(crate) struct TrustAnchorHandle {
    handle_id: u64,
}

jni_handle!(TrustAnchorHandle);
declare_handle_map!(default_handle_map_dimensions(), TrustAnchorHandle, TrustAnchor);

/// Creates a new TrustAnchor struct.
pub extern "system" fn native_init(mut env: JNIEnv, _class: JClass, root_keys: JObject) -> jlong {
    try_throwable(&mut env, |env| {
        let root_keys = JList::from_env(env, &root_keys)?;
        let root_key_set = map_byte_array_list_to_vec(env, &root_keys, |encoded| {
            CoseKey::from_slice(encoded).map_err(|err| {
                illegal_argument_exception(format!("failed to parse the root keys: {err}")).into()
            })
        })?;
        TrustAnchorHandle::try_allocate(|| {
            Ok(TrustAnchor::new::<CryptoProviderImpl>(&CoseKeySet(root_key_set)))
        })
        .map(|handle| handle.into())
        .map_err(adapt_handle_map_try_allocate_error)
    })
}

/// Returns the function to release a TrustAnchor struct.
pub extern "system" fn native_release(mut env: JNIEnv, _class: JClass, handle_id: jlong) {
    try_throwable(&mut env, |_| {
        let _ = TrustAnchorHandle::deallocate(handle_id.into())
            .map_err(adapt_handle_not_present_error)?;
        Ok(())
    })
}

pub(crate) fn register_native_methods(env: &mut JNIEnv) -> Result<(), jni::errors::Error> {
    let class = ClassDesc::new("com/google/android/security/trusttoken/TrustAnchor");
    let methods: &[NativeMethod] = &[
        NativeMethod {
            name: "native_init".into(),
            sig: TypeSignature {
                args: vec![JavaType::Object(String::from("java/util/List"))],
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
    ];
    env.register_native_methods(&class, methods)
}
