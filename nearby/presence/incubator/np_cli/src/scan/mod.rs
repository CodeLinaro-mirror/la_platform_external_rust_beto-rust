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

use crypto_provider_rustcrypto::RustCrypto;
use np_adv::{
    credential::matched::MatchedCredential, deserialization_arena, AdvDeserializationError,
    AdvDeserializationErrorDetailsHazmat, DeserializedAdvertisement,
};
use np_cli_support::credentials::CliCredentialBook;
use owo_colors::colors::css;
use owo_colors::OwoColorize;

use crate::platform::{broadcast::adb_proxy::AdbProxySource, scan};

pub(crate) mod filter;

pub(crate) async fn adb_proxy_adv_scan(
    scanning_source: AdbProxySource,
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    scan::adb_proxy::adb_proxy_adv_scan(scanning_source, service_data_handler)
}

#[cfg(feature = "bumble")]
pub(crate) async fn bumble_decode_adv(
    transport: String,
    filter_duplicates: bool,
    expiry_duration: std::time::Duration,
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    let transport = bumble::wrapper::transport::Transport::open(transport).await?;
    scan::bumble::bumble_decode_adv(
        transport,
        filter_duplicates,
        expiry_duration,
        service_data_handler,
    )
    .await
}

#[cfg(target_os = "linux")]
pub(crate) async fn host_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    scan::linux::bluez_adv_scan(service_data_handler).await
}

#[cfg(target_os = "macos")]
pub(crate) async fn host_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    //this is a blocking function call, will run forever
    scan::macos::corebt_adv_scan(service_data_handler)
}

#[cfg(all(target_os = "windows", not(feature = "bumble")))]
pub(crate) async fn host_adv_scan(
    service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    scan::windows::win_adv_scan(service_data_handler).await
}

#[cfg(all(
    not(target_os = "linux"),
    not(target_os = "macos"),
    not(all(target_os = "windows", not(feature = "bumble")))
))]
pub(crate) async fn host_adv_scan(
    _service_data_handler: ServiceDataHandler,
) -> Result<(), anyhow::Error> {
    Err(anyhow::anyhow!("Sorry, not supported on your OS"))
}

/// Callback for NP service data in the CLI scanner
pub struct ServiceDataHandler {
    credential_book: CliCredentialBook,
    /// If `Some`, contains the AST and engine used to evaluate adv filters.
    filter: Option<(rhai::AST, rhai::Engine)>,
    /// If `true`, print out the Debug text for the advertisement passed to filters.
    filter_debug_context: bool,
}

impl ServiceDataHandler {
    pub fn new(
        credential_book: CliCredentialBook,
        filter_expr: String,
        filter_debug_context: bool,
    ) -> anyhow::Result<Self> {
        let filter = if filter_expr.trim().is_empty() {
            None
        } else {
            let engine = filter::build_engine();
            // Only allow expressions, not statements.
            // Maybe allow statements in a variant that allows specifying a file?
            // Compiling will catch more egregious syntax errors, but not bad var names etc
            let filter_ast = engine.compile_expression(&filter_expr)?;
            Some((filter_ast, engine))
        };

        Ok(Self { credential_book, filter, filter_debug_context })
    }

    /// Callback to be invoked when NP svc data is found.
    ///
    /// `msg`: data from the caller to print if the NP advertisement passes the filter, if any
    /// `bytes`: NP advertisement data (contents of svc data AD)
    pub fn on_np_data(&self, msg: &str, bytes: &[u8]) {
        // Decode this adv and print it
        let arena = deserialization_arena!();
        let maybe_decoded_adv =
            np_adv::deserialize_advertisement::<_, RustCrypto>(arena, bytes, &self.credential_book);

        match maybe_decoded_adv {
            Err(AdvDeserializationError::VersionHeaderParseError) => {
                eprintln!("Failed to parse advertisement version header");
            }
            Err(AdvDeserializationError::ParseError {
                details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError,
            }) => {
                eprintln!("Parsing the overall advertisement or DE structure failed");
            }
            Err(AdvDeserializationError::ParseError {
                details_hazmat:
                    AdvDeserializationErrorDetailsHazmat::V0DataElementDeserializeError(e),
            }) => {
                eprintln!("Deserializing an individual DE from its DE contents failed: {e:?}");
            }
            Err(AdvDeserializationError::ParseError {
                details_hazmat: AdvDeserializationErrorDetailsHazmat::NoPublicDataElements,
            }) => {
                eprintln!("Non-identity DE contents must not be empty");
            }
            Ok(decoded_adv) => {
                if self.evaluate_filter(&decoded_adv) {
                    print!("{msg}");

                    match np_yaml::parser::Advertisement::try_from(&decoded_adv) {
                        Ok(yaml_adv) => {
                            println!(
                                "{}",
                                "===== Advertisement as YAML =====".fg::<css::OliveDrab>()
                            );
                            serde_yaml::to_writer(std::io::stdout(), &yaml_adv).unwrap()
                        }
                        Err(e) => {
                            eprintln!("Unable to create yaml advertisement {e:?}");
                            println!("adv: {decoded_adv:?}");
                        }
                    }
                }
            }
        }
    }

    fn evaluate_filter(&self, adv: &DeserializedAdvertisement<impl MatchedCredential>) -> bool {
        let filter_adv = match filter::Advertisement::try_from(adv) {
            Ok(a) => a,
            Err(e) => {
                eprintln!(
                    "{}",
                    format!("Could not prepare filter data: {e:?}\n\tadv: {adv:?}")
                        .fg::<css::Orange>()
                );
                return true;
            }
        };

        let context_msg = if self.filter_debug_context {
            format!("Filter data: adv = {filter_adv:?}")
        } else {
            String::new()
        };

        let passed = self
            .filter
            .as_ref()
            .map(|(ast, engine)| {
                let mut scope = rhai::Scope::new();
                scope.push("adv", filter_adv);

                engine.eval_ast_with_scope(&mut scope, ast).unwrap_or_else(|e| {
                    eprintln!("{}", format!("Could not evaluate filter: {e:?}").red());
                    false
                })
            })
            .unwrap_or(true);

        if passed && self.filter_debug_context {
            println!("{}", context_msg.dimmed());
        }

        passed
    }
}
