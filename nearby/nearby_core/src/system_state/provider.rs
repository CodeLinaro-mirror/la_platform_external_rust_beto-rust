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

use crate::system_state::{ScreenState, SystemStateProvider};
use tokio::sync::watch::{Receiver, Sender};

pub(crate) struct SystemStateProviderImpl {
    screen_state_sender: Sender<ScreenState>,
}

impl SystemStateProvider for SystemStateProviderImpl {
    fn observe_screen_state(&self) -> Receiver<ScreenState> {
        self.screen_state_sender.subscribe()
    }
}

impl SystemStateProviderImpl {
    pub(crate) fn new() -> Self {
        Self { screen_state_sender: Sender::new(ScreenState::Unlocked) }
    }
}
