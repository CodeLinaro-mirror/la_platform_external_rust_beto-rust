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
use std::time::Duration;
use tokio::select;
use tokio::sync::mpsc;
use tokio::time;

#[derive(Clone, Debug)]
enum EchoEvent {
    Number(i32),
    Sender(mpsc::Sender<i32>),
}
struct EchoProcessor {
    echo_sender: Option<mpsc::Sender<i32>>,
}

impl EventProcessor for EchoProcessor {
    type Event = EchoEvent;

    async fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> ProcessOutput {
        select! {
            echo_event = event => {
               match echo_event {
                    None => { return ProcessOutput::Stop }
                    Some(EchoEvent::Sender(sender)) => {
                        // echo_sender can be set dynamically.
                        self.echo_sender = Some(sender);
                    }
                    Some(EchoEvent::Number(n)) => {
                           self.echo_sender.as_mut().unwrap().send(n).await.unwrap();
                    }
               }
            }
            _ = time::sleep(Duration::from_millis(50)) => {
                self.echo_sender.as_mut().unwrap().send(-1).await.unwrap();
            }
        }
        ProcessOutput::Continue
    }
}

impl EchoProcessor {
    fn new() -> Self {
        Self { echo_sender: None }
    }
}

#[tokio::test(start_paused = true)]
async fn test_event_loop() {
    let echo_loop = EventLoop::new(EchoProcessor::new());

    let (echo_sender, mut echo_receiver) = mpsc::channel(100);
    echo_loop.post(EchoEvent::Sender(echo_sender));

    for n in 1..10 {
        echo_loop.post(EchoEvent::Number(n));
        let echoed_event = echo_receiver.recv().await.unwrap();
        assert_eq!(echoed_event, n);
    }

    // Wait for a timer event to be sent (triggers after 50 ms)
    let echoed_event = echo_receiver.recv().await.unwrap();
    assert_eq!(echoed_event, -1);

    echo_loop.stop();
    assert!(echo_receiver.recv().await.is_none());
}
