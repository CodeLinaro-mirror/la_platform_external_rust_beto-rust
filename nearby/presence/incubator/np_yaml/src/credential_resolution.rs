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

use crate::boxes::*;
use crate::parser::*;
use thiserror::Error;

impl UserCredential {
    // Applies this `UserCredential` to filter broadcast credentials.
    fn filter(&self, broadcast_cred: &BroadcastCredential) -> bool {
        match self {
            Self::Host => true,
            Self::IdentityToken(expected) => match expected.len() {
                ldt_np_adv::V0_IDENTITY_TOKEN_LEN => {
                    let maybe_v0_token =
                        broadcast_cred.data.clone().into_v0().map(|x| x.identity_token.bytes());
                    match maybe_v0_token {
                        Some(v0_token) => v0_token.as_slice() == expected.as_slice(),
                        None => false,
                    }
                }
                np_adv::extended::V1_IDENTITY_TOKEN_LEN => {
                    let maybe_v1_token =
                        broadcast_cred.data.clone().into_v1().map(|x| *x.identity_token.bytes());
                    match maybe_v1_token {
                        Some(v1_token) => v1_token.as_slice() == expected.as_slice(),
                        None => false,
                    }
                }
                _ => {
                    panic!("User credential identity token length should be checked in checker.rs");
                }
            },
            Self::Name(expected) => &broadcast_cred.vendor_info.name == expected,
        }
    }
}

/// Tries to get the resolutions for the given [`UserCredential`]s among the given iterator over
/// [`BroadcastCredential`]s. Returns a parallel array of matching [`BroadcastCredential`]s or
/// no-match errors in the same order as the passed user credential filters.
pub fn try_get_resolutions(
    user_creds: &[UserCredential],
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> Vec<Result<BroadcastCredential, NoMatchingLocalCredentialError>> {
    // Keeps track of the most-recently-seen match for each filter,
    // together with the count of matches.
    let mut matches_and_counts: Vec<(Option<BroadcastCredential>, usize)> =
        vec![(None, 0); user_creds.len()];
    for broadcast_cred in broadcast_creds {
        for (user_cred, match_and_count) in user_creds.iter().zip(matches_and_counts.iter_mut()) {
            let maybe_match = &mut match_and_count.0;
            let count = &mut match_and_count.1;
            if user_cred.filter(&broadcast_cred) {
                *maybe_match = Some(broadcast_cred.clone());
                *count += 1;
            }
        }
    }
    // Warn for every case where more than one credential matched the specified filters.
    for (user_credential, (_, count)) in user_creds.iter().zip(matches_and_counts.iter()) {
        if *count > 1 {
            log::warn!(
                "More than one broadcast credential matches the filter: {user_credential:?}. Selecting the most recently-generated match."

            );
        }
    }
    matches_and_counts
        .into_iter()
        .map(|(maybe_match, _)| maybe_match)
        .zip(user_creds)
        .map(|(maybe_match, user_cred)| {
            maybe_match.ok_or_else(|| NoMatchingLocalCredentialError(user_cred.clone()))
        })
        .collect()
}

/// Tries to get the resolution for the given [`UserCredential`] among the given iterator over
/// [`BroadcastCredential`]s.
pub fn try_get_resolution(
    user_credential: UserCredential,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> Result<BroadcastCredential, NoMatchingLocalCredentialError> {
    let user_credentials = vec![user_credential];
    let result = try_get_resolutions(&user_credentials, broadcast_creds);
    // Fine to unwrap, since we gave the method a list with one element.
    result.into_iter().next().unwrap()
}

#[derive(Clone, Debug, Error)]
#[error("No matching local credential for {0:?}")]
pub struct NoMatchingLocalCredentialError(UserCredential);
