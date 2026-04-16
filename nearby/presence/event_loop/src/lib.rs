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

//! This library wraps the channel to facilitates cross thread communication. When using a channel,
//! it is a repeated pattern that the receiver will be polled by a loop in a separated task. This
//! library implements this common functionality.
//!
//! The follow steps show how to use the library.
//!  * implements [`EventProcessor`];
//!  * creates an [`EventLoop`], which consumes a processor of [`EventProcessor`] by calling
//!    [`EventLoop::new(processor)`] .
//!  * the caller then can post an event by calling EventLoop::post(event). The event will be passed
//!    into [`EventProcessor::process(event)`].
//!
//! the EventLoop object can be cloned and sent, and therefore called from multiple threads to post
//! events into [`EventProcessor`].
//!
//! Example
//! ```
//! use event_loop::{EventLoop, EventProcessor, ProcessOutput};
//! use std::future::Future;
//!
//! struct EchoProcessor;
//!
//! impl EventProcessor for EchoProcessor {
//!     type Event = i32;
//!     async fn process(
//!         &mut self,
//!         event: impl Future<Output = Option<Self::Event>> + Send,
//!     ) -> ProcessOutput {
//!         match event.await {
//!             None => ProcessOutput::Stop,
//!             Some(number) => {
//!                 println!("Process number %{}", number);
//!                 ProcessOutput::Continue
//!             }
//!         }
//!     }
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() {
//!     let echo_loop = EventLoop::new(EchoProcessor{});
//!      for n in 1..10 {
//!         echo_loop.post(n);
//!      }
//! }
//! ```
//!

use std::cmp::PartialEq;
use std::future::Future;
use tokio::sync::mpsc;
use tokio::task;

/// Implements [`EventProcessor`] to process [`EventProcessor::Event`].
pub trait EventProcessor: Send + 'static {
    type Event: Send;

    /// Called when events are posted from clients.
    /// Returns [`ProcessOutput::Continue`] to receive the next event.
    /// Returns [`ProcessOutput::Stop`] to stop future events.
    fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> impl Future<Output = ProcessOutput> + Send;
}

#[derive(PartialEq)]
pub enum ProcessOutput {
    Continue,
    Stop,
}

/// Clients creates an object of [`EventLoop`] by consuming a processor of [`EventProcessor`] as
/// [`EventLoop::new(processor)`].
/// Clients then can call [`EventLoop::post(event)`] to post events into the [`EventProcessor`].
/// Call [`EventLoop::stop()`] to stop the event polling.
pub struct EventLoop<P: EventProcessor> {
    sender: mpsc::UnboundedSender<P::Event>,
}

impl<P> Clone for EventLoop<P>
where
    P: EventProcessor,
{
    fn clone(&self) -> Self {
        Self { sender: self.sender.clone() }
    }
}

impl<P: EventProcessor> EventLoop<P> {
    pub fn new(mut processor: P) -> Self {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        task::spawn(async move {
            loop {
                let event = receiver.recv();
                if processor.process(event).await == ProcessOutput::Stop {
                    break;
                }
            }
        });
        Self { sender }
    }
    pub fn post(&self, event: P::Event) {
        self.sender
            .send(event)
            .expect("The channel to EventPoller should not be closed implicitly");
    }

    pub fn stop(self) {
        /* consume itself and drop the sender. */
        drop(self);
    }
}
