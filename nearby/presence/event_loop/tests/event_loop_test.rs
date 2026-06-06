// Copyright 2025 Google LLC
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

use event_loop::{EventLoop, EventProcessor, ProcessOutput};
use std::future::Future;
use tokio::sync::mpsc;

struct EchoProcessor {
    echo_sender: mpsc::Sender<i32>,
}

impl EventProcessor for EchoProcessor {
    type Event = i32;
    async fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> ProcessOutput {
        match event.await {
            None => ProcessOutput::Stop,
            Some(number) => {
                self.echo_sender.send(number).await.unwrap();
                ProcessOutput::Continue
            }
        }
    }
}

impl EchoProcessor {
    fn new(echo_sender: mpsc::Sender<i32>) -> Self {
        Self { echo_sender }
    }
}

#[tokio::test]
async fn test_event_loop() {
    let (echo_sender, mut echo_receiver) = mpsc::channel(100);
    let echo_loop = EventLoop::new(EchoProcessor::new(echo_sender));

    for n in 1..10 {
        echo_loop.post(n);
        assert_eq!(echo_receiver.recv().await.unwrap(), n);
    }
    echo_loop.stop();
    assert!(echo_receiver.recv().await.is_none());
}
