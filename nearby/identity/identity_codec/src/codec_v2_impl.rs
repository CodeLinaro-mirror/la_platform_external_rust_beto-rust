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

use crate::api_v2::{CodecV2, ConnectivityConfig, DecodingResult, SectionEncoding};
use crate::codec_impl::CodecImpl;
use crate::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use crate::types::AdvertisementServiceData;
use async_trait::async_trait;
use crypto_provider::{CryptoProvider, CryptoRng};
use identity_manager::{
    errors::IdentityManagerError,
    types::{BroadcastSessionId, IdentityHandle, StableDeviceId},
};
use std::collections::{HashMap, HashSet};
use unified_protocol_common::{ServiceId, VisibilityScope};

#[cfg(not(feature = "encrypted_identity"))]
mod impl_v2 {
    use super::*;
    #[async_trait]
    impl<C: CryptoProvider + Send + Sync + 'static> CodecV2 for CodecImpl<C>
    where
        C::CryptoRng: CryptoRng,
    {
        fn encode(
            &self,
            sections: HashMap<VisibilityScope, SectionEncoding>,
            short_format: bool,
            connectivity_config: ConnectivityConfig,
        ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
            self.encode_v2_public_only(sections, short_format, connectivity_config)
        }

        fn decode(&self, data: &[u8]) -> Result<DecodingResult, DecodingWithVisibilityError> {
            self.decode_v2_public_only(data)
        }

        fn encode_wakeup(
            &self,
            visibility_scope: VisibilityScope,
            service_id: ServiceId,
        ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
            self.encode_wakeup_v2_public_only(visibility_scope, service_id)
        }

        fn is_decoded_device_valid(&self, _identity_handle: IdentityHandle) -> bool {
            // Public only mode does not support authentication tokens.
            false
        }

        fn is_the_same_device(
            &self,
            _stable_id: StableDeviceId,
            _broadcast_session_id: BroadcastSessionId,
        ) -> bool {
            // Public only mode does not support decryption of stable device IDs.
            false
        }

        async fn broadcast_credentials_changed(
            &self,
        ) -> Result<VisibilityScope, IdentityManagerError> {
            self.identity_manager.broadcast_credentials_changed().await
        }

        async fn discovery_credentials_changed(&self) -> Result<(), IdentityManagerError> {
            self.identity_manager.discovery_credentials_changed().await
        }

        fn rotate_broadcast_session_id(&self) {
            self.identity_manager.rotate_broadcast_session_id()
        }

        fn local_broadcast_session_id(&self) -> BroadcastSessionId {
            self.identity_manager.local_broadcast_session_id()
        }

        fn set_active_service_ids(&self, active_service_ids: HashSet<ServiceId>) {
            if let Ok(mut ids) = self.active_service_ids.write() {
                *ids = active_service_ids;
            }
        }
    }
}

#[cfg(feature = "encrypted_identity")]
mod impl_v2_encrypted {
    use super::*;
    use crypto_provider::hkdf::Hkdf;
    use identity_manager::types::BROADCAST_SESSION_HASH_SIZE;

    #[async_trait]
    impl<C: CryptoProvider + Send + Sync + 'static> CodecV2 for CodecImpl<C>
    where
        C::CryptoRng: CryptoRng,
    {
        fn encode(
            &self,
            sections: HashMap<VisibilityScope, SectionEncoding>,
            short_format: bool,
            connectivity_config: ConnectivityConfig,
        ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
            self.encode_v2(sections, short_format, connectivity_config)
        }

        fn decode(&self, data: &[u8]) -> Result<DecodingResult, DecodingWithVisibilityError> {
            self.decode_v2(data)
        }

        fn encode_wakeup(
            &self,
            visibility_scope: VisibilityScope,
            service_id: ServiceId,
        ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
            self.encode_wakeup_v2(visibility_scope, service_id)
        }

        fn is_decoded_device_valid(&self, _identity_handle: IdentityHandle) -> bool {
            unimplemented!("Implement validation of decoded device.")
        }

        fn is_the_same_device(
            &self,
            stable_id: StableDeviceId,
            broadcast_session_id: BroadcastSessionId,
        ) -> bool {
            let salt = broadcast_session_id.salt();
            let id_hash = broadcast_session_id.hash();

            let mut derived_hash = [0u8; BROADCAST_SESSION_HASH_SIZE];
            let hkdf = C::HkdfSha256::new(Some(&salt), &stable_id.0);
            // TODO: Add info label for domain separation according to protocol specification.
            if hkdf.expand(&[], &mut derived_hash).is_ok() {
                return derived_hash == id_hash;
            }
            false
        }

        async fn broadcast_credentials_changed(
            &self,
        ) -> Result<VisibilityScope, IdentityManagerError> {
            self.identity_manager.broadcast_credentials_changed().await
        }

        async fn discovery_credentials_changed(&self) -> Result<(), IdentityManagerError> {
            self.identity_manager.discovery_credentials_changed().await
        }

        fn rotate_broadcast_session_id(&self) {
            self.identity_manager.rotate_broadcast_session_id()
        }

        fn local_broadcast_session_id(&self) -> BroadcastSessionId {
            self.identity_manager.local_broadcast_session_id()
        }

        fn set_active_service_ids(&self, active_service_ids: HashSet<ServiceId>) {
            if let Ok(mut ids) = self.active_service_ids.write() {
                *ids = active_service_ids;
            }
        }
    }
}
