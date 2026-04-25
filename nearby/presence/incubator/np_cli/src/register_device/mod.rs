// Copyright 2022 Google LLC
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

use crypto_provider::CryptoProvider;

pub(crate) fn register_device_locally<C: CryptoProvider>(
    credentials_file_path: &std::path::Path,
    existing_creds: np_creds_interchange::Credentials,
) -> anyhow::Result<()> {
    // Clear out any old locally-generated credentials.
    let mut creds = np_cli_support::credentials::clear_local_credentials(existing_creds);
    // Generate new credentials.
    let mut new_creds = np_cli_support::credentials::generate_local_credentials::<C>();
    // Append new credentials to the existing list.
    creds.cred_list.append(&mut new_creds.cred_list);

    // Save out modified creds.
    np_cli_support::credentials::save_credentials(credentials_file_path, &creds)
}
