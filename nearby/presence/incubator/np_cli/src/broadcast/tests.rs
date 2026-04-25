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

use np_adv::NP_SVC_UUID;
use std::{
    collections::HashMap,
    convert::Infallible,
    fmt::{Debug, Display, Formatter},
    ops::Deref,
    sync::{atomic::AtomicBool, atomic::Ordering::Relaxed, Arc, Mutex},
    thread,
};

use crate::broadcast::{NpAdvertisementStrategy, NpAdvertiser};
use crate::platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser};
use crate::util::uuid::BleUuid;
use np_yaml::context::AdvertisementVersion;
use np_yaml::serialization::SerializedAdvertisement;

#[tokio::test]
async fn np_advertiser_calls_advertise_with_correct_data() {
    let mut np_advertiser = NpAdvertiser {
        ble_advertiser: SpyBleAdvertiser::new(),
        strategy: NpAdvertisementStrategy::ServiceData,
    };

    np_advertiser
        .advertise(SerializedAdvertisement::new(AdvertisementVersion::V0, vec![1, 2, 3]))
        .await
        .unwrap();

    let advertisements_guard =
        np_advertiser.ble_advertiser.processed_advertisements.lock().unwrap();

    let spy_adv = &advertisements_guard[0];
    let extended = spy_adv.extended.unwrap();
    let data = spy_adv.data.as_ref().unwrap();
    let expected_data: HashMap<_, _> = [(BleUuid::Uuid16(NP_SVC_UUID), vec![1, 2, 3])].into();
    assert_eq!(&expected_data, data);
    assert!(!extended);
}

#[tokio::test]
async fn np_advertiser_calls_advertise_with_correct_data_multiple_threads() {
    // Use tokio mutex since `advertise`, an async fn, needs called while holding on to the mutex
    let np_advertiser = Arc::new(tokio::sync::Mutex::new(NpAdvertiser {
        ble_advertiser: SpyBleAdvertiser::new(),
        strategy: NpAdvertisementStrategy::ServiceData,
    }));

    let handles: Vec<_> = (0..10)
        .map(|_| {
            let np_adv = np_advertiser.clone();
            thread::spawn(|| async move {
                for _ in 0..10 {
                    let mut np_adv_guard = np_adv.lock().await;
                    let handle = np_adv_guard
                        .advertise(SerializedAdvertisement::new(
                            AdvertisementVersion::V0,
                            vec![1, 2, 3],
                        ))
                        .await
                        .unwrap();
                    handle.stop_advertising().await.unwrap();
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap().await;
    }

    let advertiser_guard = np_advertiser.lock().await;
    let advertisements_guard =
        &advertiser_guard.ble_advertiser.processed_advertisements.lock().unwrap();
    let advertisements: Vec<_> =
        advertisements_guard.deref().iter().map(|x| x.data.clone()).collect();

    let expected: Vec<_> = (0..100) // 10 threads, 10 iterations per thread
        .map(|_| {
            let adv: Option<HashMap<_, _>> =
                Some([(BleUuid::Uuid16(NP_SVC_UUID), vec![1, 2, 3])].into());
            adv
        })
        .collect();

    assert_eq!(expected, advertisements)
}

#[tokio::test]
async fn np_advertisement_handle_calls_stop_advertising() {
    let mut np_advertiser = NpAdvertiser {
        ble_advertiser: SpyBleAdvertiser::new(),
        strategy: NpAdvertisementStrategy::ServiceData,
    };

    let handle = np_advertiser
        .advertise(SerializedAdvertisement::new(AdvertisementVersion::V0, vec![1, 2, 3]))
        .await
        .unwrap();

    let stopped = handle.handle.stopped.clone();

    handle.stop_advertising().await.unwrap();

    assert!(stopped.load(Relaxed))
}

#[derive(Debug)]
pub(crate) struct SpyAdvertisementError {}

impl Display for SpyAdvertisementError {
    fn fmt(&self, _f: &mut Formatter<'_>) -> std::fmt::Result {
        Ok(())
    }
}

impl std::error::Error for SpyAdvertisementError {}

#[derive(Debug, Default)]
struct SpyBleAdvertisement {
    extended: Option<bool>,
    data: Option<HashMap<BleUuid, Vec<u8>>>,
}

impl BleAdvertisement for SpyBleAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        self.data = Some(data);
    }
    fn set_extended(&mut self, extended: bool) {
        self.extended = Some(extended);
    }
}

struct SpyBleAdvertisementHandle {
    stopped: Arc<AtomicBool>,
}

impl BleAdvertisementHandle for SpyBleAdvertisementHandle {
    type StopError = Infallible;

    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        self.stopped.store(true, Relaxed);
        Ok(())
    }
}

/// Thread safe list of advertisements provided by users of [SpyBleAdvertiser]
type AdvertisementHistory = Mutex<Vec<SpyBleAdvertisement>>;

struct SpyBleAdvertiser {
    processed_advertisements: AdvertisementHistory,
}

impl SpyBleAdvertiser {
    pub fn new() -> Self {
        Self { processed_advertisements: Mutex::new(vec![]) }
    }
}

impl BleAdvertiser for SpyBleAdvertiser {
    type Advertisement = SpyBleAdvertisement;
    type AdvertisementHandle = SpyBleAdvertisementHandle;
    type AdvertisementError = SpyAdvertisementError;

    async fn advertise(
        &mut self,
        adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        self.processed_advertisements.lock().unwrap().push(adv);
        Ok(SpyBleAdvertisementHandle { stopped: Arc::new(false.into()) })
    }
}
