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

#![allow(dead_code)]

pub const SETTINGS_WEBTRANSPORT_MAX_SESSIONS: u64 = 0xc671706a;
pub const SETTINGS_H3_DATAGRAM: u64 = 0x33;
pub const SETTINGS_QPACK_MAX_TABLE_CAPACITY: u64 = 0x01;
pub const SETTINGS_MAX_FIELD_SECTION_SIZE: u64 = 0x06;

pub const CONTROL_STREAM_TYPE: u64 = 0x00;
pub const QPACK_ENCODER_STREAM_TYPE: u64 = 0x02;
pub const QPACK_DECODER_STREAM_TYPE: u64 = 0x03;

pub const WEBT_BIDI_STREAM_TYPE: u64 = 0x41;
pub const WEBT_UNIDI_STREAM_TYPE: u64 = 0x54;

pub const SETTINGS_FRAME_TYPE: u64 = 0x04;

pub const MAX_STREAM_BUFFER_SIZE: usize = 1024 * 1024; // 1MB to prevent OOM
