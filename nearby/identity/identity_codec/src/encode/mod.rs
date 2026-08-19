// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::{ConnectivityConfig, SectionEncoding, ServiceSpecificInfo};
use crate::codec_impl::CodecImpl;
use crate::errors::EncodingWithVisibilityError;
use crate::types::AdvertisementServiceData;
use crypto_provider::{CryptoProvider, CryptoRng};
use std::collections::HashMap;
use unified_protocol_common::{ServiceId, VisibilityScope};
use up_adv::buffer::AdvBuffer;
use up_adv::default_vec_buffer;
use up_adv::v0::data_elements::service_info::{
    AddServiceError, ServiceId as UpServiceId, ServiceInformationDataElement,
    SupportedServicesDataElement,
};
use up_adv::v0::serialize::{
    AddDataElementError, AdvBuilder, SectionBuilder, UnencryptedSectionEncoder,
};
use up_adv::ArrayVec;

pub const WAKEUP_ADV_MAX_LEN: usize = 27;

pub(crate) mod advertisement;
pub(crate) mod oob;

#[cfg(test)]
pub(crate) use oob::MAX_DEVICE_NAME_LEN;
