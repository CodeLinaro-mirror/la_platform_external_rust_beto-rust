// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

extern crate cc;

use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=src/presence_ffi_test.c");
    println!("cargo:rerun-if-changed=../presence_rust/include/endpoint_info_ffi.h");
    let source = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../presence_rust/include/endpoint_info_ffi.h");
    let destination =
        Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/endpoint_info_ffi.h");
    let err_msg = &format!("Failed to copy FFI C header from {source:?} to {destination:?}.");
    std::fs::copy(source, destination).expect(err_msg);
    cc::Build::new().file("src/presence_ffi_test.c").compile("lib_presence_ffi_test.a");
}
