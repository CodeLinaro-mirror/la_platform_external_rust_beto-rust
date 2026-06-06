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

//! (Not an example) A tool to help install the dissector with Wireshark. Users are encouraged to
//! use the `install.sh` wrapper script instead.

use std::{ffi::OsStr, fs::File, io::Write, path::Path};

use anyhow::anyhow;
use clap::Parser;
use log::info;
use std::path::PathBuf;

fn confirm_overwrite(path: &Path) -> bool {
    if path.exists() {
        eprintln!("{path:?} already exists.");
        eprint!("  Overwrite? (y/n) ");
        let mut buf = String::new();
        std::io::stdin().read_line(&mut buf).unwrap();
        buf == "y\n"
    } else {
        true // File doesn't exist, no need to prompt
    }
}

fn get_or_create_wireshark_plugin_dir() -> anyhow::Result<PathBuf> {
    let home_dir = dirs::home_dir().ok_or_else(|| anyhow!("Cannot find home directory"))?;
    let wireshark_plugin_dir = home_dir.join(".config/wireshark/plugins");
    std::fs::create_dir_all(&wireshark_plugin_dir)?;
    Ok(wireshark_plugin_dir)
}

fn install_with_copy(so_file_bytes: &[u8], so_filename: &OsStr) -> anyhow::Result<()> {
    let wireshark_plugin_dir = get_or_create_wireshark_plugin_dir()?;
    let so_file_dest = wireshark_plugin_dir.join(so_filename);
    if !confirm_overwrite(&so_file_dest) {
        anyhow::bail!("Abort");
    }
    info!("Writing dylib file to {:?}", &so_file_dest);
    std::fs::write(&so_file_dest, so_file_bytes)?;

    let lua_file_path = wireshark_plugin_dir.join("nearby_presence_dissector.lua");
    if !confirm_overwrite(&lua_file_path) {
        anyhow::bail!("Abort")
    } else {
        let _ignore_result = std::fs::remove_file(&lua_file_path);
    }
    let mut lua_file = File::create(&lua_file_path)?;
    let mut lua_script_template = String::from(include_str!("../../nearby_presence_dissector.lua"));
    let to_replace = r#"get_development_cpath("REPLACED BY install.rs")"#;
    let replace_index = lua_script_template
        .find(to_replace)
        .ok_or_else(|| anyhow!("Cannot find get_development_cpath to replace"))?;
    lua_script_template.replace_range(
        replace_index..(replace_index + to_replace.len()),
        &format!("\"{}\"", so_file_dest.to_string_lossy()),
    );
    lua_file.write_all(lua_script_template.as_bytes())?;
    info!("Writing plugin lua script to {:?}", &lua_file_path);
    Ok(())
}

/// Create a symlink from .config/wireshark/plugins/nearby_presence_dissector.lua to
/// nearby_presence_dissector.lua in this crate.
fn install_with_symlink() -> anyhow::Result<()> {
    let wireshark_plugin_dir = get_or_create_wireshark_plugin_dir()?;

    let lua_file_path = wireshark_plugin_dir.join("nearby_presence_dissector.lua");
    if lua_file_path.is_symlink() {
        return Ok(());
    }
    if !confirm_overwrite(&lua_file_path) {
        anyhow::bail!("Abort")
    } else {
        let _ignore_result = std::fs::remove_file(&lua_file_path);
    }
    let source_lua_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(file!()) // file!() is relative to the workspace root
        .parent()
        .unwrap() // nearby/presence/incubator/np_dissect/installer/src
        .parent()
        .unwrap() // nearby/presence/incubator/np_dissect/installer
        .parent()
        .unwrap() // nearby/presence/incubator/np_dissect
        .join("nearby_presence_dissector.lua");
    symlink_file(source_lua_path, &lua_file_path)?;
    info!("Symlinking plugin lua script to {:?}", lua_file_path);
    Ok(())
}

#[cfg(target_os = "windows")]
fn symlink_file<P: AsRef<Path>, Q: AsRef<Path>>(original: P, link: Q) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(original, link)
}

#[cfg(not(target_os = "windows"))]
fn symlink_file<P: AsRef<Path>, Q: AsRef<Path>>(original: P, link: Q) -> std::io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

#[derive(Parser)]
struct Cli {
    /// Whether to install in development mode.
    #[arg(long, default_value_t = false)]
    dev: bool,
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    if cli.dev {
        anyhow::ensure!(
            std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
            "--dev can only be used with `cargo run`"
        );
        install_with_symlink()?;
        // Output used by develop.sh to populate NP_DISSECTOR_DYLIB_PATH
        println!("{}", env!("CARGO_CDYLIB_FILE_NP_DISSECT"));
    } else {
        let dylib_bytes = include_bytes!(env!("CARGO_CDYLIB_FILE_NP_DISSECT"));
        let filename = Path::new(env!("CARGO_CDYLIB_FILE_NP_DISSECT"))
            .file_name()
            .ok_or_else(|| anyhow!("Unable to get file name for .so file"))?;
        install_with_copy(dylib_bytes, filename)?;
        println!("Installation completed successfully. Open Wireshark to use this dissector.")
    }
    Ok(())
}
