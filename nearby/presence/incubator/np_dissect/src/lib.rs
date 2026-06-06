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

use std::{io::Write, path::PathBuf};

use anyhow::anyhow;
use crypto_provider_default::CryptoProviderImpl;
use ldt_np_adv::V0Salt;
use log::{debug, info, warn};
use mlua::prelude::*;
use np_adv::extended::deserialize::dev_tools::V1EncryptionScheme;
use np_adv::{
    credential::{book::CredentialBook, v0::V0DiscoveryCryptoMaterial},
    deserialization_arena,
};

/// The Nearby Presence disssector object that is given to the lua side. methods accessible from the
/// lua side can be seen in the `impl LuaUserData` block below.
struct NpDissector {
    cached_credential_book: Option<np_cli_support::credentials::CliCredentialBook>,
    cached_credentials_path: Option<PathBuf>,
}

// Clone is needed for this to be used in lua async functions. Since OwnedCredentialSource isn't
// cloneable, we just abandon the cache and create a new one.
impl Clone for NpDissector {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl NpDissector {
    /// Decrypt the given input bytes (the ciphertext in the Encrypted Identity DE) and the salt
    /// (2 bytes) and return the decrypted bytes.
    fn decrypt_v0(
        &mut self,
        credentials_path: PathBuf,
        input_bytes: &[u8],
        salt: &[u8],
    ) -> anyhow::Result<Vec<u8>> {
        let salt_arr: [u8; 2] = salt.try_into()?;
        self.reload_credentials(credentials_path)?
            .v0_iter()
            .filter_map(|(cm, _)| {
                let ldt = cm.ldt_adv_cipher::<CryptoProviderImpl>();
                let padder = ldt_np_adv::salt_padder::<CryptoProviderImpl>(V0Salt::from(salt_arr));
                let ldt_result =
                    ldt.decrypt_and_verify(input_bytes, &padder).map(|(token, plaintext)| {
                        let mut vec = token.as_slice().to_vec();
                        vec.extend_from_slice(plaintext.as_slice());
                        vec
                    });
                debug!("LDT result={ldt_result:?}");
                ldt_result.ok()
            })
            .next()
            .ok_or_else(|| anyhow!("No suitable credential found"))
    }

    /// Decrypt the given input bytes (the encrypted section without header) and return the decrypted
    /// bytes and the encryption method.
    fn decrypt_v1(
        &mut self,
        credentials_path: PathBuf,
        header_byte: u8,
        section_bytes: &[u8],
    ) -> anyhow::Result<(Vec<u8>, &'static str)> {
        let mut section_bytes_with_header = Vec::<u8>::with_capacity(section_bytes.len() + 1);
        section_bytes_with_header.push(section_bytes.len() as u8);
        section_bytes_with_header.extend_from_slice(section_bytes);
        let credentials = self.reload_credentials(credentials_path)?;
        let arena = deserialization_arena!();
        np_adv::extended::deserialize::dev_tools::deser_decrypt_v1_section_bytes_for_dev_tools::<
            _,
            CryptoProviderImpl,
        >(arena, credentials, header_byte, &section_bytes_with_header)
        .map(|(decrypted_array_view, encryption_scheme)| {
            (
                decrypted_array_view.as_slice().to_vec(),
                match encryption_scheme {
                    V1EncryptionScheme::Mic => "Mic",
                },
            )
        })
        .map_err(|e| anyhow!("{e:?}"))
    }

    /// Deserializes the input bytes into a somewhat user-friendly format.
    ///
    /// Each item in the returned vec will be displayed in a separate line in Wireshark.
    // TODO: If we add serde to the deserialized structs we can use mlua::ser to create a Lua friendly
    //       format.
    fn deserialize(
        &mut self,
        credentials_path: PathBuf,
        input_bytes: &[u8],
    ) -> anyhow::Result<Vec<String>> {
        let empty_credential_source = np_creds_interchange::Credentials { cred_list: vec![] };
        let (empty_credential_source, _) =
            np_cli_support::credentials::get_credential_book_for_credentials::<CryptoProviderImpl>(
                empty_credential_source,
            );
        let credential_source =
            self.reload_credentials(credentials_path).unwrap_or(&empty_credential_source);
        let arena = deserialization_arena!();
        let adv = np_adv::deserialize_advertisement::<_, CryptoProviderImpl>(
            arena,
            input_bytes,
            credential_source,
        )
        .map_err(|e| match e {
            np_adv::AdvDeserializationError::VersionHeaderParseError => {
                LuaError::external(format!("{e:?}"))
            }
            np_adv::AdvDeserializationError::ParseError { details_hazmat } => {
                // Since this is a developer tool we expose the error details to aid in debugging
                match details_hazmat {
                    np_adv::AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError => {
                        LuaError::external(
                            "Parsing the overall advertisement or DE structure failed",
                        )
                    }
                    np_adv::AdvDeserializationErrorDetailsHazmat::V0DataElementDeserializeError(
                        data_element_error,
                    ) => LuaError::external(format!(
                        "Deserializing DE contents failed: {data_element_error:?}"
                    )),
                    np_adv::AdvDeserializationErrorDetailsHazmat::NoPublicDataElements => {
                        LuaError::external("Non-identity DE contents must not be empty")
                    }
                }
            }
        })?;
        debug!("deserialize result={adv:?}");
        Ok(format!("{adv:#?}").lines().map(|s| s.to_owned()).collect::<Vec<_>>())
    }

    fn reload_credentials(
        &mut self,
        credentials_path: PathBuf,
    ) -> anyhow::Result<&np_cli_support::credentials::CliCredentialBook> {
        if self.cached_credential_book.is_none()
            || Some(&credentials_path) != self.cached_credentials_path.as_ref()
        {
            info!("Initializing dissector with credentials at {credentials_path:?}");
            let maybe_loaded_credentials = std::fs::File::open(&credentials_path)
                .map_err(|e| {
                    warn!("Error opening credentials file: {e:?}");
                })
                .and_then(|credentials_file| {
                    let buf_reader = std::io::BufReader::new(credentials_file);
                    np_creds_interchange::Credentials::try_parse_from_interchange_format::<
                        _,
                        CryptoProviderImpl,
                    >(buf_reader)
                    .map_err(|e| {
                        warn!("Error parsing credentials file: {e:?}");
                    })
                })
                .ok();
            if let Some(loaded_credentials) = maybe_loaded_credentials {
                let (cred_book, _) =
                    np_cli_support::credentials::get_credential_book_for_credentials::<
                        CryptoProviderImpl,
                    >(loaded_credentials);
                self.cached_credential_book = Some(cred_book);
                self.cached_credentials_path = Some(credentials_path);
            }
        }
        self.cached_credential_book
            .as_ref()
            .ok_or_else(|| anyhow!("Failed to load credential source"))
    }

    fn new() -> Self {
        Self { cached_credential_book: None, cached_credentials_path: None }
    }

    fn dump_credentials(&self, credentials_path: PathBuf) -> anyhow::Result<String> {
        if !credentials_path.exists() {
            return Err(anyhow!(
                concat!(
                "Credentials path {credentials_path:?} does not exist. Use an existing ",
                "populated .npcreds format file or obtain one from np_web. \n\n",
                "To change to a different location, go to Wireshark > Preferences > Protocols > ",
                "NEARBY_PRESENCE."
            ),
                credentials_path = credentials_path
            ));
        }
        let mut buf = Vec::<u8>::new();
        writeln!(buf, "Loading credentials from {credentials_path:?}")?;
        let credentials_file = std::fs::File::open(credentials_path)?;
        let buf_reader = std::io::BufReader::new(credentials_file);
        let credentials = np_creds_interchange::Credentials::try_parse_from_interchange_format::<
            _,
            CryptoProviderImpl,
        >(buf_reader)?;
        np_cli_support::dump_credentials::dump_credentials::<_>(&mut buf, &credentials)
            .map_err(LuaError::external)?;
        Ok(String::from_utf8(buf)?)
    }
}

impl LuaUserData for NpDissector {
    fn add_fields<'lua, F: LuaUserDataFields<'lua, Self>>(_fields: &mut F) {}

    fn add_methods<'lua, M: LuaUserDataMethods<'lua, Self>>(methods: &mut M) {
        methods.add_method_mut("dump_credentials", |lua, this, (credentials_path,): (String,)| {
            // The return value is a pair (status: bool, result: ValueOrError) that resembles
            // lua's pcall.
            match this.dump_credentials(PathBuf::from(credentials_path)) {
                Ok(result) => (true, result).into_lua_multi(lua),
                Err(e) => (false, e.to_string()).into_lua_multi(lua),
            }
        });

        methods.add_method_mut(
            "deserialize",
            |lua, this, (credentials_path, input_bytes): (String, LuaString)| {
                // The return value is a pair (status: bool, result: ValueOrError) that resembles
                // lua's pcall.
                match this.deserialize(PathBuf::from(credentials_path), input_bytes.as_bytes()) {
                    Ok(result) => (true, result).into_lua_multi(lua),
                    Err(e) => (false, e.to_string()).into_lua_multi(lua),
                }
            },
        );

        methods.add_method_mut(
            "decrypt_v0",
            |lua, this, (credentials_path, input_bytes, salt): (String, LuaString<'lua>, LuaString<'lua>)| {
                // The return value is a pair (status: bool, result: ValueOrError) that resembles
                // lua's pcall.
                match this.decrypt_v0(PathBuf::from(credentials_path), input_bytes.as_bytes(), salt.as_bytes()) {
                    Ok(decrypted_bytes) => {
                        (true, lua.create_string(&decrypted_bytes)?).into_lua_multi(lua)
                    }
                    Err(e) => (false, e.to_string()).into_lua_multi(lua),
                }
            },
        );

        methods.add_method_mut(
            "decrypt_v1",
            |lua,
             this,
             (credentials_path, header_bytes, section_bytes): (
                String,
                LuaString<'lua>,
                LuaString<'lua>,
            )| {
                let header_byte_slice = header_bytes.as_bytes();
                if header_byte_slice.len() != 1 {
                    return Err(LuaError::external("Header byte must have length 1"));
                }
                // The return value is a pair (status: bool, result: ValueOrError) that resembles
                // lua's pcall.
                match this.decrypt_v1(
                    PathBuf::from(credentials_path),
                    header_byte_slice[0],
                    section_bytes.as_bytes(),
                ) {
                    Ok((decrypted_bytes, enryption_scheme)) => {
                        (true, lua.create_string(&decrypted_bytes)?, enryption_scheme)
                            .into_lua_multi(lua)
                    }
                    Err(e) => (false, e.to_string()).into_lua_multi(lua),
                }
            },
        );
    }
}

#[mlua::lua_module]
fn np_dissect(lua: &Lua) -> LuaResult<LuaTable> {
    // Ignore errors initializing, since it could have been initialized already when this plugin is
    // being reloaded by Wireshark, or if another dissector also use env_logger.
    env_logger::try_init().unwrap_or_default();
    let exports = lua.create_table()?;
    exports.set("create", lua.create_function(|lua, _: ()| NpDissector::new().into_lua(lua))?)?;
    exports.set(
        "DEFAULT_CREDENTIALS_PATH",
        np_cli_support::get_default_credentials_file_path().to_string_lossy().into_lua(lua)?,
    )?;
    Ok(exports)
}
