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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// A dummy implementation of `WifiDirectMedium` for JNI.
#[derive(Debug)]
pub struct JniWifiDirect;

#[async_trait]
impl WifiDirectMedium for JniWifiDirect {
    async fn create_group(
        &mut self,
        _config: WifiDirectGroupConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        Err(WifiDirectError::NotAvailable)
    }

    async fn connect_to_group(
        &mut self,
        _group: WifiDirectGroupJoinRequest,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        Err(WifiDirectError::NotAvailable)
    }

    async fn remove_group(
        &mut self,
        _group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError> {
        Err(WifiDirectError::NotAvailable)
    }
}
