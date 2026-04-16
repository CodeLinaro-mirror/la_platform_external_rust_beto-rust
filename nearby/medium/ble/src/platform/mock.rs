// Copyright 2025 Google LLC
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

use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, BleApi, BleLibError, BleState, Capabilities,
    ScanError, ScanHandle, ScanRequest,
};
use async_trait::async_trait;
use std::any::Any;
use std::time::Duration;
use tokio::sync::watch::Receiver;

mockall::mock! {
    pub Ble {}

     #[async_trait]
    impl BleApi for Ble {
        fn get(request_timeout: Duration) -> Result<Self, BleLibError> where Self: Sized;
        fn clone_box(&self) -> Box<dyn BleApi>;
        async fn start_scan(&self, request: ScanRequest, ) -> Result<Box<dyn ScanHandle + Send + Sync>, ScanError>;
        async fn start_advertise(&self, request: AdvertiseRequest,) -> Result<Box<dyn AdvertiseHandle + Send + Sync>, AdvertiseError>;
        fn get_capabilities(&self) -> Capabilities;
        fn get_state(&self) -> Result<BleState, BleLibError>;
        fn settings_watch(&self) -> Result<Receiver<BleState>, BleLibError>;
    }
}
