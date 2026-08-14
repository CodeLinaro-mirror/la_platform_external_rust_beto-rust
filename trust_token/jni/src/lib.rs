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

//! JNI bindings for the trust_token library.

use std::ffi::c_void;

use jni::{
    sys::{jint, JNI_VERSION_1_6},
    JavaVM,
};
use pourover::exception::try_throwable;

mod key;
mod trust_anchor;
mod trust_token;
mod utils;

#[allow(non_snake_case)]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
/// Registers JNI methods.
pub extern "system" fn JNI_OnLoad(vm: JavaVM, _: *mut c_void) -> jint {
    let mut env = vm.get_env().expect("Cannot get reference to the JNIEnv");
    try_throwable(&mut env, |env| {
        key::register_native_methods(env)?;
        trust_anchor::register_native_methods(env)?;
        trust_token::register_native_methods(env)?;
        Ok(())
    });
    // This is the highest version supported by Android.
    JNI_VERSION_1_6
}
