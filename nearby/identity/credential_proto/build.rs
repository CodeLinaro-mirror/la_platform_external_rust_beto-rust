// Copyright 2023 Google LLC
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

fn main() {
    let proto_files = vec![
        "credential.proto",
        "credential_book.proto",
        "broadcast_credential.proto",
        "metadata.proto",
        "saved_device_record.proto",
    ];

    #[allow(clippy::expect_used)]
    protobuf_codegen::CodeGen::new()
        .dependency(protobuf_well_known_types::get_dependency("protobuf_well_known_types"))
        .includes(["proto"].iter())
        .inputs(proto_files)
        .generate_and_compile()
        .expect("proto generation failed");
}
