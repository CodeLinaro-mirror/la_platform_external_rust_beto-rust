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

use crate::metadata::DeviceType::DEVICE_TYPE_PHONE;
use crate::metadata::Metadata;
use protobuf::Message;
use std::{fs, path::Path};

#[test]
fn test_serialize_deserialize() {
    let mut metadata = Metadata::new();
    metadata.device_name = "test_device".to_string();
    metadata.account_name = "test_account".to_string();
    metadata.user_name = "test_user".to_string();
    metadata.device_type = DEVICE_TYPE_PHONE.into();
    metadata.device_profile_url = "test_url".to_string();
    metadata.bluetooth_mac_address = [0x00, 0x01].to_vec();
    let encoded = metadata.write_to_bytes().unwrap();
    let mut decoded = Metadata::new();
    decoded.merge_from_bytes(&encoded).unwrap();
    assert_eq!(decoded, metadata);
}

#[test]
#[should_panic]
fn test_serialize_deserialize_fail() {
    let mut metadata = Metadata::new();
    let mut incorrect_metadata = Metadata::new();
    metadata.device_name = "test_device".to_string();
    metadata.account_name = "test_account".to_string();
    metadata.user_name = "test_user".to_string();
    metadata.device_type = DEVICE_TYPE_PHONE.into();
    metadata.device_profile_url = "test_url".to_string();
    metadata.bluetooth_mac_address = [0x00, 0x01].to_vec();
    incorrect_metadata.device_name = "another device".to_string();
    let encoded = metadata.write_to_bytes().unwrap();
    let mut decoded = Metadata::new();
    decoded.merge_from_bytes(&encoded).unwrap();
    assert_eq!(decoded, incorrect_metadata);
}

#[test]
fn check_proto_needs_update() {
    let current_file_path = env!("CARGO_MANIFEST_DIR").to_string() + "/src/metadata.rs";
    let newly_generated_file_path = env!("OUT_DIR").to_string() + "/proto/metadata.rs";
    if let Some(diff_str) = diff_file(&newly_generated_file_path, &current_file_path) {
        panic!("file '{current_file_path}' needs to be updated.\n\n{diff_str}\n");
    }
}
// Ignore the first 17 lines of the generated proto files, since that contains the apache header and
// version numbers of rust-protobuf and protoc that may differ based on the host machine configuration.
const DIFF_IGNORE_LINES: usize = 17;
fn diff_file<P: AsRef<Path>>(left: P, right: P) -> Option<String> {
    let left_content = fs::read_to_string(left).unwrap();
    let right_content = fs::read_to_string(right).unwrap();
    let diff = &diff::lines(&left_content, &right_content)[DIFF_IGNORE_LINES..];
    let line_diffs = diff
        .iter()
        .filter_map(|d| match d {
            diff::Result::Left(l) => Some(format!("-{l}")),
            diff::Result::Both(_, _) => None,
            diff::Result::Right(r) => Some(format!("+{r}")),
        })
        .collect::<Vec<String>>();
    if line_diffs.is_empty() {
        None
    } else {
        Some(line_diffs.join("\n"))
    }
}
