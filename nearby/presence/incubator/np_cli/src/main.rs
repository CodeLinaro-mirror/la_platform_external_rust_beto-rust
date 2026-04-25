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

//! CLI interface for Nearby Presence.
#![deny(missing_docs)]

#[cfg(feature = "bumble")]
use bumble::wrapper::{pyo3, pyo3_asyncio};
use clap::Parser as _;
use crypto_provider::CryptoProvider;
use crypto_provider_rustcrypto::RustCrypto;
use env_logger::Env;
use log::warn;
use np_cli_support::dump_credentials;
use np_yaml::serialization::SerializedAdvertisement;
use std::{fmt, path};

use crate::platform::broadcast::adb_proxy::AdbProxySource;
#[cfg(feature = "bumble")]
use crate::platform::broadcast::bumble::BumbleDeviceConfig;
use crate::scan::ServiceDataHandler;

mod broadcast;
mod platform;
mod register_device;
mod scan;
mod util;

#[cfg(test)]
mod tests;

#[cfg(feature = "bumble")]
#[pyo3_asyncio::tokio::main]
async fn main() -> pyo3::PyResult<()> {
    do_main().await.map_err(|e| e.into())
}

#[cfg(not(feature = "bumble"))]
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    do_main().await
}

async fn do_main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(Env::default().default_filter_or("info")).init();

    let cli = Cli::parse();

    let credentials_file_path =
        cli.credentials_path.unwrap_or_else(np_cli_support::get_default_credentials_file_path);
    if !credentials_file_path.exists() {
        log::info!("Creating empty credentials file at {credentials_file_path:?}");
        let creds = np_creds_interchange::Credentials { cred_list: vec![] };
        np_cli_support::credentials::save_credentials(&credentials_file_path, &creds)?;
    }
    let creds =
        np_cli_support::credentials::load_stored_credentials::<RustCrypto>(&credentials_file_path)?;

    match cli.subcommand {
        Subcommand::Scan { command, filter, filter_debug_context } => {
            let (cred_book, has_creds) =
                np_cli_support::credentials::get_credential_book_for_credentials::<RustCrypto>(
                    creds,
                );

            if !has_creds {
                warn!("No discovery credentials were loaded from the stored credentials");
                warn!("You will only be able to read public advertisements");
                warn!("Consider running register-device-locally.");
            }

            let service_data_handler =
                ServiceDataHandler::new(cred_book, filter, filter_debug_context)?;
            match command {
                ScanCommand::Host => scan::host_adv_scan(service_data_handler).await?,
                ScanCommand::AdbProxy { device_serial } => {
                    scan::adb_proxy_adv_scan(
                        AdbProxySource { device_serial },
                        service_data_handler,
                    )
                    .await?;
                }
                #[cfg(feature = "bumble")]
                ScanCommand::Bumble { transport, filter_duplicates, dedup_expiry_secs } => {
                    scan::bumble_decode_adv(
                        transport,
                        filter_duplicates,
                        std::time::Duration::from_secs(dedup_expiry_secs),
                        service_data_handler,
                    )
                    .await?
                }
            }
        }
        Subcommand::DumpCredentials => {
            dump_credentials::dump_credentials::<_>(std::io::stdout(), &creds)?
        }
        Subcommand::RegisterDeviceLocally => {
            register_device::register_device_locally::<RustCrypto>(&credentials_file_path, creds)?;
            log::info!("Successfully saved credentials locally to {:?}", &credentials_file_path);
        }
        Subcommand::Broadcast { command } => match command {
            BroadcastCommand::Host { advertisement_path } => {
                broadcast::host_broadcast(serialize_advertisement_from_path::<RustCrypto>(
                    creds,
                    &advertisement_path,
                )?)
                .await?
            }
            BroadcastCommand::AdbProxy { device_serial, advertisement_path } => {
                broadcast::adb_proxy_broadcast(
                    AdbProxySource { device_serial },
                    serialize_advertisement_from_path::<RustCrypto>(creds, &advertisement_path)?,
                )
                .await?
            }
            #[cfg(feature = "bumble")]
            BroadcastCommand::Bumble { transport, device_config, advertisement_path } => {
                let config = match device_config {
                    Some(config_path) => BumbleDeviceConfig::Json(config_path),
                    None => BumbleDeviceConfig::NameAndAddress {
                        name: "NP CLI Bumble".into(),
                        // The two most significant bits must be 11 to qualify as a random static
                        // address. Since the String representation is MSB first, then the first two
                        // bits must be 11.
                        address: "F0:F1:F2:F3:F4:F5".into(),
                    },
                };
                broadcast::bumble_broadcast(
                    &transport,
                    &config,
                    serialize_advertisement_from_path::<RustCrypto>(creds, &advertisement_path)?,
                )
                .await?
            }
        },
        Subcommand::InstallAdbProxySnippet { overwrite, apk_path } => {
            util::install_adb_proxy_snippet(overwrite, apk_path)?
        }
    };

    Ok(())
}

/// Blanket error emitted by the CLI whenever we can't parse+serialize an adv file
#[derive(Debug)]
struct FailedToReadAdvertisementError;

impl fmt::Display for FailedToReadAdvertisementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Not broadcasting advertisement: Errors occurred when processing YAML file")
    }
}

impl std::error::Error for FailedToReadAdvertisementError {}

/// Attempts to serialize the advertisement YAML file at the given file path
fn serialize_advertisement_from_path<C: CryptoProvider>(
    creds: np_creds_interchange::Credentials,
    file_path: &str,
) -> anyhow::Result<SerializedAdvertisement> {
    let loaded_advertisement = np_yaml::load_advertisement_from_file(file_path)?;
    let broadcast_creds = np_yaml::broadcast_creds_from_interchange_format(creds);
    np_yaml::try_serialize_advertisement_print_errors::<C>(loaded_advertisement, broadcast_creds)
        .map_err(|_| FailedToReadAdvertisementError.into()) //More in-depth errors are already printed to stderr
}

#[derive(clap::Parser, Debug)]
struct Cli {
    #[clap(subcommand)]
    subcommand: Subcommand,

    /// The NP credentials interchange format file to look for credentials in.
    /// Defaults to [os data directory]/np_cli/creds.npcreds
    #[arg(long)]
    credentials_path: Option<path::PathBuf>,
}

#[derive(clap::Subcommand, Debug)]
enum Subcommand {
    /// Scan for NP advertisements from this machine
    Scan {
        #[command(subcommand)]
        command: ScanCommand,
        /// Only show advertisements that pass the provided filter expression.
        ///
        /// A filter expression is a [Rhai](https://rhai.rs/book/) expression that must evaluate
        /// to a boolean. A representation of the NP adv data is provided as an `adv` local
        /// variable in the context used to evaluate the expression.
        ///
        /// See `--filter-debug-context`.
        ///
        /// # Examples
        ///
        /// Only show v0 advertisements that contain a DE of type 6:
        ///
        /// `... scan --filter 'adv.v0_des.some(|d| d.de_type == 6)' ...`
        ///
        /// Only v1:
        ///
        /// `... scan --filter 'adv.version == 1' ... `
        ///
        #[arg(long, default_value_t=String::new())]
        filter: String,
        /// If set, for each advertisement print out the data passed to the `filter` expression to
        /// help figure out how to write the correct filter.
        #[arg(long)]
        filter_debug_context: bool,
    },
    /// Prints the downloaded credentials available in the current working
    /// directory.
    DumpCredentials,
    /// Generates local credentials, but unlike register-device, these
    /// credentials are not uploaded to the NP server, and are only
    /// usable from the same instance of the NP CLI
    RegisterDeviceLocally,
    /// Broadcast a NP advertisement described by the given YAML file.
    Broadcast {
        #[command(subcommand)]
        command: BroadcastCommand,
    },
    /// Install the APK needed to use the `adb-proxy` Bluetooth stack onto attached Android devices
    InstallAdbProxySnippet {
        /// Overwrite existing installs, if any
        #[arg(long)]
        overwrite: bool,
        /// Path to the APK to install, if it's not in the default location
        #[arg(long)]
        apk_path: Option<path::PathBuf>,
    },
}

#[derive(Debug, clap::Subcommand)]
enum BroadcastCommand {
    Host {
        /// Path to YAML file describing the advertisement contents
        advertisement_path: String,
    },
    AdbProxy {
        /// Path to YAML file describing the advertisement contents
        advertisement_path: String,

        /// The serial number of the device to use with the ADB proxy.
        #[arg(long, env = "ANDROID_SERIAL")]
        device_serial: String,
    },
    #[cfg(feature = "bumble")]
    Bumble {
        /// Path to YAML file describing the advertisement contents
        advertisement_path: String,

        /// The Bumble transport to use.
        ///
        /// <https://google.github.io/bumble/transports/index.html>
        #[arg(long)]
        transport: String,

        /// Path to a Bumble device config JSON file to use when broadcasting.
        /// When not specified, name="NP CLI Bumble", address="F0:F1:F2:F3:F4:F5".
        #[arg(long)]
        device_config: Option<path::PathBuf>,
    },
}

#[derive(Debug, clap::Subcommand)]
enum ScanCommand {
    Host,
    AdbProxy {
        /// The serial number of the device to use with the ADB proxy.
        #[arg(long)]
        device_serial: String,
    },
    #[cfg(feature = "bumble")]
    Bumble {
        /// The Bumble transport to use.
        ///
        /// <https://google.github.io/bumble/transports/index.html>
        #[arg(long)]
        transport: String,

        /// Filter duplicate advertisements
        #[arg(long, default_value_t = false)]
        filter_duplicates: bool,

        /// How long before a deduplicated advertisement that hasn't been seen in a while is considered
        /// fresh again, in seconds
        #[arg(long, default_value_t = 10, requires = "filter_duplicates")]
        dedup_expiry_secs: u64,
    },
}
