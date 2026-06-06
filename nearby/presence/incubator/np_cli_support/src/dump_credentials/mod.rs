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

use std::io;

/// Prints the given `np_creds_interchange` format credentials as a JSON string.
pub fn dump_credentials<W: io::Write>(
    mut writer: W,
    creds: &np_creds_interchange::Credentials,
) -> anyhow::Result<()> {
    let json = creds.try_write_as_json()?;
    let pretty_json = jsonformat::format(&json, jsonformat::Indentation::TwoSpace);
    write!(&mut writer, "{}", &pretty_json)?;
    Ok(())
}
