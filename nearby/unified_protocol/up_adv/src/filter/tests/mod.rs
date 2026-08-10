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

use crate::credential::book::CredentialBookBuilder;
use crate::credential::matched::KeySeedMatchedCredential;
use crate::filter::{FilterOptions, FixedFilter, IdentityFilterType, NoMatch};
use crypto_provider_default::CryptoProviderImpl;

#[test]
fn test_fixed_filter_no_match_empty_book() {
    let empty_cred_book =
        CredentialBookBuilder::<KeySeedMatchedCredential>::build_cached_slice_book::<
            0,
            0,
            CryptoProviderImpl,
        >(&[], &[]);

    let filter = FilterOptions::Fixed(FixedFilter::new(IdentityFilterType::Any));

    // Header 0x02 (V0, Encrypted Fixed Format) + 23 bytes of dummy payload (starts with 0 hint)
    let mut adv = [0u8; 24];
    adv[0] = 0x02; // Header
    adv[1] = 0x00; // Identity hint (must be 0)
                   // rest can be 0

    let result = filter.match_advertisement::<_, CryptoProviderImpl>(&empty_cred_book, &adv);

    assert_eq!(Err(NoMatch), result);
}
