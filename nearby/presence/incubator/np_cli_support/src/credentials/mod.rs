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

use crypto_provider::{CryptoProvider, CryptoRng};
use np_adv::credential::matched::EmptyMatchedCredential;
use np_adv::credential::{
    book::{CredentialBookBuilder, PrecalculatedOwnedCredentialBook},
    MatchableCredential,
};
use std::path::Path;

/// Loads the credentials (if any) from the specified file.
pub fn load_stored_credentials<C: CryptoProvider>(
    credentials_file: &Path,
) -> anyhow::Result<np_creds_interchange::Credentials> {
    let credentials_file = std::fs::File::open(credentials_file)?;
    let credentials_file = std::io::BufReader::new(credentials_file);
    let credentials = np_creds_interchange::Credentials::try_parse_from_interchange_format::<_, C>(
        credentials_file,
    )?;
    Ok(credentials)
}

/// Given a set of credentials, clears out all locally-generated credentials.
pub fn clear_local_credentials(
    creds: np_creds_interchange::Credentials,
) -> np_creds_interchange::Credentials {
    let cred_list = creds
        .cred_list
        .into_iter()
        .filter(|cred| &cred.vendor_info.vendor_format_name != "np_cli_local")
        .collect();
    np_creds_interchange::Credentials { cred_list }
}

/// Generates a "local" set of credentials consisting of a
/// randomized V0+V1 broadcast credential together with its
/// associated discovery credentials. The vendor-specific information
/// will be such that the "name" field will be populated with "np_cli_local_broadcast"
/// and "np_cli_local_discovery", respectively, and the "vendor_format_name" field
/// with "np_cli_local".
// TODO: Maybe update np_yaml so that `UserCredential#Host` filters on these?
pub fn generate_local_credentials<C: CryptoProvider>() -> np_creds_interchange::Credentials {
    let mut rng = C::CryptoRng::new();
    let key_seed: [u8; 32] = rng.gen();
    let v0_identity_token: [u8; 14] = rng.gen();
    let v1_identity_token: [u8; 16] = rng.gen();
    let broadcast_credential = np_creds_interchange::BothBroadcastCredential {
        key_seed,
        v0_crypto: np_creds_interchange::V0BroadcastCryptoMaterials {
            identity_token: v0_identity_token,
        },
        v1_crypto: np_creds_interchange::V1BroadcastCryptoMaterials {
            identity_token: v1_identity_token,
        },
    };
    let discovery_credential = broadcast_credential.derive_discovery_credential::<C>();

    let broadcast_credential =
        np_creds_interchange::BroadcastCredential::Both(broadcast_credential);
    let discovery_credential =
        np_creds_interchange::DiscoveryCredential::Both(discovery_credential);

    let broadcast_vendor_info = np_creds_interchange::VendorInformation {
        name: "np_cli_local_broadcast".to_owned(),
        vendor_format_name: "np_cli_local".to_owned(),
        ..Default::default()
    };

    let discovery_vendor_info = np_creds_interchange::VendorInformation {
        name: "np_cli_local_discovery".to_owned(),
        vendor_format_name: "np_cli_local".to_owned(),
        ..Default::default()
    };

    let broadcast_credential = np_creds_interchange::Credential {
        data: broadcast_credential.into(),
        vendor_info: broadcast_vendor_info,
    };

    let discovery_credential = np_creds_interchange::Credential {
        data: discovery_credential.into(),
        vendor_info: discovery_vendor_info,
    };

    np_creds_interchange::Credentials {
        cred_list: vec![broadcast_credential, discovery_credential],
    }
}

/// Stores the specified credentials in the specified file.
/// If the file already exists, its contents will be overwritten.
/// Otherwise, a new file will be created.
pub fn save_credentials(
    credentials_file: &Path,
    credentials: &np_creds_interchange::Credentials,
) -> anyhow::Result<()> {
    let credentials_file = std::fs::File::create(credentials_file)?;
    credentials.try_write_as_interchange_format(credentials_file, flate2::Compression::best())?;
    Ok(())
}

// TODO: Add a tighter integration with match-data.
pub type CliCredentialBook = PrecalculatedOwnedCredentialBook<EmptyMatchedCredential>;

/// Constructs a `CliCredentialBook` for advertisement discovery from the given
/// creds-interchange-format credentials. Also returns a status code indicating
/// whether or not the given credentials collection had at least one discovery
/// credential, which may be employed to warn the user about needing to generate
/// or load credentials prior to scanning for encrypted advertisements.
pub fn get_credential_book_for_credentials<C: CryptoProvider>(
    credentials: np_creds_interchange::Credentials,
) -> (CliCredentialBook, bool) {
    let discovery_creds = credentials.cred_list.into_iter().filter_map(|cred| match cred.data {
        np_creds_interchange::CredentialVariant::DiscoveryCred(data) => Some(data),
        _ => None,
    });
    // TODO: Maybe propagate vendor info as match data?
    let mut v0_discovery_creds = Vec::new();
    let mut v1_discovery_creds = Vec::new();
    for discovery_cred in discovery_creds {
        if let Some(v0_discovery_cred) = discovery_cred.clone().into_v0() {
            v0_discovery_creds.push(MatchableCredential {
                discovery_credential: v0_discovery_cred,
                match_data: EmptyMatchedCredential,
            });
        }
        if let Some(v1_discovery_cred) = discovery_cred.into_v1() {
            v1_discovery_creds.push(MatchableCredential {
                discovery_credential: v1_discovery_cred,
                match_data: EmptyMatchedCredential,
            });
        }
    }
    let nonempty = !v0_discovery_creds.is_empty() || !v1_discovery_creds.is_empty();
    let book = CredentialBookBuilder::build_precalculated_owned_book::<C>(
        v0_discovery_creds,
        v1_discovery_creds,
    );
    (book, nonempty)
}
