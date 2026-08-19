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

//! Provides filtering APIs to determine whether or not a buffer of bytes represents
//! a valid Nearby Presence advertisement and if so which was its corresponding identity
//! it matched with. Used as a first pass option to quickly check if a buffer should
//! further processed.
use crate::credential::book::CredentialBook;
use crate::credential::fixed::FixedDiscoveryCryptoMaterial;
use crate::credential::matched::MatchedCredential;
use crate::header::{FixedFormatType, V0AdvHeader};
use core::fmt::Debug;
use crypto_provider::CryptoProvider;

#[cfg(test)]
mod tests;

/// The options to filter for in an advertisement payload.
pub enum FilterOptions {
    /// Filter criteria for matching against only Fixed advertisements
    Fixed(FixedFilter),
    /// Filter criteria for matching against only Standard advertisements
    Standard(StandardFilter),
    /// Criteria to filter for in both Fixed and Standard advertisements
    Either(FixedFilter, StandardFilter),
}

/// Error returned when no advertisement matching the criteria was found.
#[derive(PartialEq, Debug)]
pub struct NoMatch;

/// Error returned if the provided slice is of invalid length
#[derive(PartialEq, Debug)]
pub struct InvalidLength;

/// The criteria of what to filter for in a Fixed advertisement.
pub struct FixedFilter {
    identity: IdentityFilterType,
}

impl FixedFilter {
    /// Creates a new FixedFilter with the given identity criteria.
    pub fn new(identity: IdentityFilterType) -> Self {
        Self { identity }
    }
}

/// The type of identity to filter for.
pub enum IdentityFilterType {
    /// Filter only on public identity advertisements
    Public,
    /// Filter only on private identity advertisements
    Private,
    /// Don't filter on any specific identity type
    Any,
}

/// Returned by the filter API indicating the status and in the case of private identity the key seed
/// which matched the decrypted advertisement
#[derive(Debug, PartialEq)]
pub enum FilterResult<M: MatchedCredential> {
    /// A public identity advertisement matching the filter criteria was detected.
    Public,
    /// A Private identity advertisement matching the filter criteria was detected and decrypted
    /// with the matched credential.
    Private(M),
}

impl FilterOptions {
    /// WARNING: This does not perform signature verification on the advertisement, even if it detects
    /// a valid advertisement it does not verify it. Verification must occur before further processing
    /// of the adv.
    ///
    /// Returns `Ok` if a advertisement was detected which matched the filter criteria, and `Err` otherwise.
    pub fn match_advertisement<'a, B, P>(
        &self,
        cred_book: &'a B,
        adv: &[u8],
    ) -> Result<FilterResult<B::Matched>, NoMatch>
    where
        B: CredentialBook<'a>,
        P: CryptoProvider,
    {
        V0AdvHeader::parse(adv)
            .map(|(remaining, header)| match header.fixed_format_type() {
                FixedFormatType::Encrypted => {
                    let filter = match self {
                        FilterOptions::Fixed(filter) => filter,
                        FilterOptions::Either(filter, _) => filter,
                        _ => return Err(NoMatch),
                    };
                    filter.match_encrypted_fixed_adv::<B, P>(cred_book, remaining)
                }
                FixedFormatType::Unencrypted | FixedFormatType::WakeUp => {
                    // Unencrypted and WakeUp fixed format are not fully supported yet.
                    Err(NoMatch)
                }
                FixedFormatType::NoFixedFormat => {
                    // This is a Standard advertisement.
                    let filter = match self {
                        FilterOptions::Standard(filter) => filter,
                        FilterOptions::Either(_, filter) => filter,
                        _ => return Err(NoMatch),
                    };
                    filter.match_standard_adv::<B, P>(cred_book, remaining, header)
                }
            })
            .map_err(|_| NoMatch)?
    }
}

impl FixedFilter {
    fn match_encrypted_fixed_adv<'a, B, P>(
        &self,
        cred_book: &'a B,
        remaining: &[u8],
    ) -> Result<FilterResult<B::Matched>, NoMatch>
    where
        B: CredentialBook<'a>,
        P: CryptoProvider,
    {
        match self.identity {
            IdentityFilterType::Private | IdentityFilterType::Any => {
                // Fixed format encrypted length must be exactly 23 bytes.
                if remaining.len() != 23 {
                    return Err(NoMatch);
                }
                let identity_hint = remaining[0];
                if identity_hint != 0 {
                    return Err(NoMatch);
                }
                let short_salt_bytes: [u8; 2] = remaining[1..3].try_into().map_err(|_| NoMatch)?;
                let v0_salt = ldt_np_adv::V0Salt::from(short_salt_bytes);
                let salt_padder = ldt_np_adv::salt_padder::<P>(v0_salt);
                let actual_ciphertext = &remaining[3..];

                for (crypto_material, match_data) in cred_book.fixed_iter() {
                    let ldt = crypto_material.ldt_adv_cipher::<P>();
                    if ldt.decrypt_and_verify(actual_ciphertext, &salt_padder).is_ok() {
                        return Ok(FilterResult::Private(match_data.clone()));
                    }
                }
                Err(NoMatch)
            }
            _ => Err(NoMatch),
        }
    }
}

/// The criteria of what to filter for in a Standard advertisement.
pub struct StandardFilter;

impl StandardFilter {
    /// Filter for the provided criteria returning success if the advertisement bytes successfully
    /// match the filter criteria
    #[allow(clippy::extra_unused_type_parameters)]
    fn match_standard_adv<'a, B, P>(
        &self,
        _cred_book: &'a B,
        _remaining: &[u8],
        _header: V0AdvHeader,
    ) -> Result<FilterResult<B::Matched>, NoMatch>
    where
        B: CredentialBook<'a>,
        P: CryptoProvider,
    {
        // Standard filter is not implemented yet.
        todo!()
    }
}
