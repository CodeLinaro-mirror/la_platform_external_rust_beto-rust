// Copyright 2023 Google LLC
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

//! Generate Endpoint Info header file.

const C_CONFIG: &str = "endpoint_info_ffi.toml";
const C_OUTPUT_HEADER_FILE: &str = "include/endpoint_info_ffi.h";
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn main() {
    let crate_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();

    println!("cargo:rerun-if-changed={C_CONFIG}");
    println!("cargo:rerun-if-changed=build.rs");
    track_dir(std::path::Path::new("src"));

    let config_file = format!("{crate_dir}/{C_CONFIG}");
    let config = cbindgen::Config::from_file(config_file).expect("Config file should exist");
    generate_c_header(&crate_dir, config);
}

#[allow(clippy::unwrap_used)]
fn track_dir(dir: &std::path::Path) {
    if dir.is_dir() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                track_dir(&path);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

fn generate_c_header(crate_dir: &String, config: cbindgen::Config) {
    let output_header_file = format!("{crate_dir}/{C_OUTPUT_HEADER_FILE}");
    generate_header(&output_header_file, crate_dir, config);
}

#[allow(clippy::expect_used)]
fn generate_header(output_file: &String, crate_dir: &String, config: cbindgen::Config) {
    let _ = cbindgen::generate_with_config(crate_dir, config)
        .map_err(|e| println!("cargo:warning=ERROR: {e}"))
        .expect("c header file generation failed")
        .write_to_file(output_file);
}
