// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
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

use crate::Http3Error;
use std::future::Future;
use std::sync::mpsc;
use std::thread::JoinHandle;
use tokio::sync::oneshot::{self, Sender};

/// RAII handle encapsulating a dedicated background OS worker thread and its shutdown signal.
///
/// Encapsulating the thread handle and shutdown sender inside `WorkerHandle` centralizes connection
/// lifecycle management across HTTP/3 client/server endpoints:
/// - **1:1 OS Thread Scaling**: Spawns a dedicated OS thread per endpoint to safely isolate
///   BoringSSL FFI state (`!Send`/`!Sync`). High-concurrency consumers should pool connections to
///   manage OS thread resource limits.
/// - **Non-Blocking Teardown in Drop**: When dropped, `WorkerHandle` signals shutdown without
///   blocking the thread (`JoinHandle::join`), detaching the background OS thread. To synchronously
///   wait for thread termination, call `shutdown()`.
pub(crate) struct WorkerHandle {
    shutdown_tx: Option<Sender<()>>,
    #[allow(dead_code)]
    thread_handle: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub(crate) fn new(shutdown_tx: Sender<()>, thread_handle: JoinHandle<()>) -> Self {
        Self { shutdown_tx: Some(shutdown_tx), thread_handle: Some(thread_handle) }
    }

    /// Spawns a dedicated background OS thread and runs the provided worker factory within a
    /// single-threaded Tokio runtime. Blocks the calling thread until initialization completes or
    /// fails, propagating startup errors synchronously.
    pub(crate) fn spawn_worker<F, Fut>(
        thread_name: impl Into<String>,
        factory: F,
    ) -> Result<Self, Http3Error>
    where
        F: FnOnce() -> Result<Fut, Http3Error> + Send + 'static,
        Fut: Future<Output = ()>,
    {
        let thread_name = thread_name.into();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let (init_tx, init_rx) = mpsc::channel();

        let thread_name_clone = thread_name.clone();
        let thread_handle = std::thread::Builder::new()
            .name(thread_name.clone())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = init_tx.send(Err(Http3Error::InternalError(format!(
                            "Failed to build Tokio runtime for {thread_name_clone}: {e}"
                        ))));
                        return;
                    }
                };
                let _guard = rt.enter();

                let worker_fut = match factory() {
                    Ok(fut) => {
                        let _ = init_tx.send(Ok(()));
                        fut
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                rt.block_on(async move {
                    tokio::select! {
                        _ = worker_fut => {},
                        _ = &mut shutdown_rx => {
                            log::debug!("Shutdown signal received, exiting worker.");
                        }
                    }
                });
            })
            .map_err(|e| {
                Http3Error::InternalError(format!(
                    "Failed to spawn OS thread for {thread_name}: {e}"
                ))
            })?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(WorkerHandle::new(shutdown_tx, thread_handle)),
            Ok(Err(e)) => {
                let _ = thread_handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread_handle.join();
                Err(Http3Error::InternalError(
                    "Worker thread terminated unexpectedly during initialization".to_string(),
                ))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn shutdown(mut self) {
        if let Some(shutdown_tx) = self.shutdown_tx.take() {
            let _ = shutdown_tx.send(());
        }
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Signals shutdown without blocking (`handle.join()`) on the OS thread.
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if let Some(shutdown_tx) = self.shutdown_tx.take() {
            let _ = shutdown_tx.send(());
        }
    }
}
