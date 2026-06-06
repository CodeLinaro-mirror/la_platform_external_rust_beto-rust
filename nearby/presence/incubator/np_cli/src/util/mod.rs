// Copyright 2022 Google LLC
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

use anyhow::{anyhow, Context};
use std::io::BufRead;
use std::{env, ffi, io, iter, path, process, thread};

pub(crate) mod uuid;

const SNIPPET_PKG: &str = "com.google.ambient.bluetooth_advertiser_tool";

pub(crate) fn install_adb_proxy_snippet(
    overwrite: bool,
    apk_path: Option<path::PathBuf>,
) -> anyhow::Result<()> {
    let apk_path = apk_path
        .map(|p| p.as_os_str().to_os_string())
        .or(env::var("CARGO_MANIFEST_DIR").ok().map(|d| {
            let mut p = path::Path::new(&d).to_path_buf();
            p.push("android_bluetooth_proxy/android/apk/android_bluetooth_proxy.apk");
            p.into_os_string()
        }))
        .ok_or(anyhow!("No APK specified, and not running via Cargo -- specify `apk-path`"))?;
    println!("APK: {apk_path:?}");

    let handles = adb_device_serials()?
        .into_iter()
        .map(|serial| {
            let apk_path = apk_path.clone();
            let handle = thread::spawn(move || {
                if overwrite {
                    println!("{serial}: Uninstalling");
                    run_cmd(
                        path::Path::new("."),
                        &path::Path::new("adb"),
                        ["-s", &serial, "uninstall", SNIPPET_PKG],
                    )?;
                    println!("{serial}: Done");
                }
                println!("{serial}: Installing");
                run_cmd(
                    path::Path::new("."),
                    &path::Path::new("adb"),
                    ["-s", &serial, "install", "-d", "-r", "-g"]
                        .iter()
                        .map(|s| ffi::OsStr::new(s).to_os_string())
                        .chain(iter::once(apk_path)),
                )
                .context(format!("serial: {serial}"))?;

                println!("{serial}: Done");
                Ok(())
            });

            Ok(handle)
        })
        .collect::<Result<Vec<thread::JoinHandle<anyhow::Result<()>>>, anyhow::Error>>()?;

    for h in handles {
        h.join().map_err(|e| anyhow!("thread failed: {e:?}"))??;
    }

    Ok(())
}

fn adb_device_serials() -> anyhow::Result<Vec<String>> {
    run_cmd(path::Path::new("."), &path::Path::new("adb"), ["devices"]).map(|stdout| {
        stdout
            .split('\n')
            // skip header
            .skip(1)
            .filter(|l| !l.is_empty())
            .filter_map(|line| line.split('\t').next())
            .map(|s| s.to_string())
            .collect()
    })
}

// borrowed and simplified from `build_scripts`

/// Run a cmd with explicit args directly without a shell.
///
/// Return Ok if the process completed normally.
pub(crate) fn run_cmd<P, A, S>(dir: &path::Path, cmd: &P, args: A) -> anyhow::Result<String>
where
    P: AsRef<path::Path> + ?Sized,
    A: Clone + IntoIterator<Item = S>,
    S: AsRef<ffi::OsStr>,
{
    let mut child = process::Command::new(cmd.as_ref())
        .current_dir(dir)
        .args(args)
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped())
        .spawn()?;

    let stdout_thread = spawn_accum_thread(child.stdout.take().expect("stdout must be present"));
    let stderr_thread = spawn_accum_thread(child.stderr.take().expect("stderr must be present"));

    let status = child.wait()?;

    let stdout = stdout_thread.join().expect("stdout thread panicked");
    let stderr = stderr_thread.join().expect("stderr thread panicked");

    match status.code() {
        None => {
            eprintln!("Process terminated by signal");
            Err(anyhow!("Process terminated by signal"))
        }
        Some(0) => Ok(stdout),
        Some(n) => {
            eprintln!("Exit code: {n}, stderr: {stderr}");
            Err(anyhow!("Exit code: {n}"))
        }
    }
}

/// Spawn a thread that accumulate all output lines and return it
fn spawn_accum_thread<R>(input: R) -> thread::JoinHandle<String>
where
    R: io::Read + Send + 'static,
{
    thread::spawn(move || {
        let mut line = String::new();
        let mut all_output = String::new();
        let mut buf_read = io::BufReader::new(input);

        loop {
            line.clear();
            match buf_read.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    all_output.push_str(&line);
                }
                // TODO do something smarter for non-UTF8 output
                Err(e) => eprintln!("Could not read line: {e:?}"),
            }
        }

        all_output
    })
}
