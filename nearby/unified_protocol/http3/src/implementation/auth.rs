// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

#[cfg(not(any(feature = "blaze", feature = "soong")))]
mod boring;
#[cfg(not(any(feature = "blaze", feature = "soong")))]
pub(crate) use boring::*;

#[cfg(feature = "blaze")]
mod bssl;
#[cfg(feature = "blaze")]
pub(crate) mod bssl_auth_extension;
#[cfg(feature = "blaze")]
pub(crate) mod bssl_interim;
#[cfg(feature = "blaze")]
pub(crate) use bssl::*;

#[cfg(feature = "soong")]
mod legacy_quiche;
#[cfg(feature = "soong")]
pub(crate) use legacy_quiche::*;
