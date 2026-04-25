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

use base64::engine::{general_purpose, Engine};
use log::{debug, error};
use pathsearch::find_executable_in_path;
use std::path::Path;
use std::{collections::HashMap, convert::Infallible, error::Error, fmt, sync::mpsc};

use crate::platform::broadcast::{BleAdvertisement, BleAdvertisementHandle, BleAdvertiser};
use crate::util::{self, uuid::BleUuid};

const CALL_FREQUENCY_MILLIS: usize = 1000;

/// Specifies the attached android device to use for bluetooth operations.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct AdbProxySource {
    /// The serial # of the attached device [as shown in `adb devices`].
    pub device_serial: String,
}

#[derive(Debug)]
pub(crate) struct ProxyProcessFailure {
    pub error_text: String,
}

impl fmt::Display for ProxyProcessFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "android_bluetooth_proxy errored with message: {}", &self.error_text)
    }
}

impl Error for ProxyProcessFailure {}

#[derive(Debug)]
pub(crate) enum AdbProxyError {
    ProxyProcessFailed(ProxyProcessFailure),
    FailedToInvokeProxy(anyhow::Error),
    ProxyNotInPath,
}

impl Error for AdbProxyError {}

impl From<ProxyProcessFailure> for AdbProxyError {
    fn from(proxy_process_failure: ProxyProcessFailure) -> Self {
        AdbProxyError::ProxyProcessFailed(proxy_process_failure)
    }
}

impl fmt::Display for AdbProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdbProxyError::ProxyProcessFailed(e) => e.fmt(f),
            AdbProxyError::FailedToInvokeProxy(e) => {
                write!(f, "android_bluetooth_proxy failed to start: {e}")
            }
            AdbProxyError::ProxyNotInPath => {
                write!(f, "android_bluetooth_proxy.py was not found in the system PATH.")
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct AdbProxyAdvertisement {
    extended: bool,
    data: HashMap<BleUuid, Vec<u8>>,
}

impl BleAdvertisement for AdbProxyAdvertisement {
    fn set_svc_data(&mut self, data: HashMap<BleUuid, Vec<u8>>) {
        self.data = data;
    }
    fn set_extended(&mut self, extended: bool) {
        self.extended = extended;
    }
}

pub(crate) struct AdbProxyAdvertisementHandle {
    termination_sender: mpsc::Sender<()>,
    join_handle: std::thread::JoinHandle<Result<(), AdbProxyError>>,
}

impl BleAdvertisementHandle for AdbProxyAdvertisementHandle {
    type StopError = Infallible;

    async fn stop_advertising(self) -> Result<(), Self::StopError> {
        let send_result = self.termination_sender.send(());
        // Regardless of what happened with sending the termination signal,
        // join the child thread.
        let join_result = self.join_handle.join();

        // Now, inspect what all happened. Child thread got terminated,
        // but it may have terminated in error, so we should report those.
        join_result
            .map(|child_process_result| {
                if send_result.is_err() {
                    debug!("Failed to send termination signal to child, but it terminated anyway?");
                }
                if let Err(e) = child_process_result {
                    panic!("Child process failed: {e}");
                }
            })
            .expect("Child process shouldn't be panicking");

        Ok(())
    }
}

pub(crate) struct AdbProxyAdvertiser {
    source: AdbProxySource,
}

impl From<AdbProxySource> for AdbProxyAdvertiser {
    fn from(source: AdbProxySource) -> Self {
        Self { source }
    }
}

impl BleAdvertiser for AdbProxyAdvertiser {
    type Advertisement = AdbProxyAdvertisement;
    type AdvertisementHandle = AdbProxyAdvertisementHandle;
    type AdvertisementError = AdbProxyError;

    async fn advertise(
        &mut self,
        mut adv: Self::Advertisement,
    ) -> Result<Self::AdvertisementHandle, Self::AdvertisementError> {
        check_proxy_in_path()?;

        let device_serial = self.source.device_serial.clone();

        let extended = adv.extended;

        // Adb proxy only grabs the one service ID
        let (uuid, payload) = adv.data.drain().next().unwrap();
        let uuid = uuid.to_uuid().to_string();

        // Encode the payload as base64
        let base64_adv = general_purpose::STANDARD.encode(payload);

        // If we can advertise at least once, its worth spawning a thread.
        advertise(&device_serial, extended, &uuid, &base64_adv)?;

        let (termination_sender, termination_receiver) = mpsc::channel();
        let join_handle = std::thread::spawn(move || {
            loop {
                match termination_receiver.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        advertise(&device_serial, extended, &uuid, &base64_adv).inspect_err(
                            |_e| {
                                eprintln!(
                                    "Android bluetooth proxy failed, will not be invoked any more."
                                );
                            },
                        )?
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        error!("Termination signal sender got disconnected somehow?");
                        break;
                    }
                    Ok(_) => {
                        break; // Successfully got told to stop
                    }
                };
            }
            Ok(())
        });
        Ok(AdbProxyAdvertisementHandle { termination_sender, join_handle })
    }
}

/// Checks whether/not android_bluetooth_proxy.py is present
/// in the system PATH.
pub(crate) fn check_proxy_in_path() -> Result<(), AdbProxyError> {
    find_executable_in_path("android_bluetooth_proxy.py")
        .map(|_| ())
        .ok_or(AdbProxyError::ProxyNotInPath)
}

fn advertise(
    device_serial: &str,
    extended: bool,
    uuid: &str,
    adv_payload: &str,
) -> Result<(), AdbProxyError> {
    let extended_arg = if extended { "True" } else { "False" };
    util::run_cmd(
        Path::new("."),
        "android_bluetooth_proxy.py",
        [
            "advertise",
            device_serial,
            extended_arg,
            uuid,
            &CALL_FREQUENCY_MILLIS.to_string(),
            adv_payload,
        ],
    )
    .map_err(AdbProxyError::FailedToInvokeProxy)?;

    Ok(())
}
