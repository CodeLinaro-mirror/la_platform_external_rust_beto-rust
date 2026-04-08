// Copyright 2024 Google LLC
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

use std::ffi::OsStr;

use xshell::cmd;

#[derive(clap::Subcommand, Debug, Clone)]
pub enum CargoWorkspaceSubcommand {
    /// Checks test, clippy, and cargo deny in the workspace
    CheckWorkspace(CargoOptions),
    /// Checks the formatting of the workspace
    CheckFormat(FormatterOptions),
}

impl CargoWorkspaceSubcommand {
    pub fn run<S: AsRef<OsStr>>(
        &self,
        sh: &xshell::Shell,
        tag: &str,
        args: impl IntoIterator<Item = S> + Copy,
    ) -> anyhow::Result<()> {
        match self {
            CargoWorkspaceSubcommand::CheckWorkspace(cargo_options) => {
                cargo_options.check_workspace(sh, tag, args)
            }
            CargoWorkspaceSubcommand::CheckFormat(formatter_options) => {
                formatter_options.check_format(sh)
            }
        }
    }
}

#[derive(clap::Args, Debug, Clone, Default)]
pub struct CargoOptions {
    #[arg(long, help = "whether to run cargo with --locked")]
    pub locked: bool,
    #[arg(long, help = "gather coverage metrics")]
    pub coverage: bool,
}

impl CargoOptions {
    /// Run `cargo test` or `cargo llvm-cov` depending on the configured options.
    pub fn test<'sh, S: AsRef<OsStr>>(
        &self,
        sh: &'sh xshell::Shell,
        tag: &str,
        args: impl IntoIterator<Item = S> + Copy,
    ) -> xshell::Cmd<'sh> {
        let locked = if self.locked { "--locked" } else { "" };
        if self.coverage {
            cmd!(
                sh,
                "cargo llvm-cov {locked} --workspace {args...} --lcov --output-path target/{tag}.info -- --color=always"
            )
        } else {
            cmd!(
                sh,
                "cargo test {locked} --workspace {args...} -- --color=always"
            )
        }
    }

    /// Run the default set of checks on a cargo workspace
    pub fn check_workspace<S: AsRef<OsStr>>(
        &self,
        sh: &xshell::Shell,
        tag: &str,
        args: impl IntoIterator<Item = S> + Copy,
    ) -> anyhow::Result<()> {
        self.test(sh, tag, args).run()?;
        cmd!(
            sh,
            "cargo clippy --all-targets --workspace {args...} -- --deny warnings"
        )
        .run()?;

        self.run_cargo_deny(sh)?;

        // ensure the docs are valid (cross-references to other code, etc)
        cmd!(
            sh,
            "cargo doc --quiet --workspace {args...} --no-deps --document-private-items
                --target-dir target/dist_docs/{tag}"
        )
        .env("RUSTDOCFLAGS", "--deny warnings")
        .run()?;
        Ok(())
    }

    fn run_cargo_deny(&self, sh: &xshell::Shell) -> anyhow::Result<()> {
        // We use .ignore_status().output() to capture the output even if it fails.
        let output = cmd!(sh, "cargo deny --workspace check")
            .ignore_status()
            .output()?;

        if output.status.success() {
            return Ok(());
        }

        let err_str = String::from_utf8_lossy(&output.stderr);
        let is_network_error =
            err_str.contains("failed to fetch advisory database") || err_str.contains("IO error");

        if is_network_error {
            eprintln!("Warning: cargo deny network/IO error. Retrying in offline mode...");
            cmd!(sh, "cargo deny --workspace check --offline").run()?;
            return Ok(());
        }

        Err(anyhow::anyhow!(
            "cargo deny failed with status {}: {err_str}",
            output.status
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xshell::Shell;

    #[test]
    fn test_cargo_deny_offline_fallback() {
        let sh = Shell::new().unwrap();
        let temp_dir = sh.create_temp_dir().unwrap();
        sh.change_dir(temp_dir.path());

        #[cfg(unix)]
        {
            let cargo_deny_script = r#"#!/bin/sh
for arg in "$@"; do
    if [ "$arg" = "--offline" ]; then
        touch "offline_called"
        exit 0
    fi
done
echo "failed to fetch advisory database" >&2
exit 1
"#;
            sh.write_file("cargo-deny", cargo_deny_script).unwrap();
            cmd!(sh, "chmod +x cargo-deny").run().unwrap();
        }
        #[cfg(windows)]
        {
            let mock_rs = r#"
fn main() {
    if std::env::args().any(|a| a == "--offline") {
        std::fs::write("offline_called", "").unwrap();
        std::process::exit(0);
    } else {
        eprintln!("failed to fetch advisory database");
        std::process::exit(1);
    }
}
"#;
            sh.write_file("mock.rs", mock_rs).unwrap();
            cmd!(sh, "rustc -o cargo-deny.exe mock.rs").run().unwrap();
        }

        // Add current dir to PATH so our fake cargo is found
        let mut paths = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        paths.insert(0, temp_dir.path().to_path_buf());
        let new_path = std::env::join_paths(paths).unwrap();

        let sh_with_path = Shell::new().unwrap();
        sh_with_path.change_dir(temp_dir.path());
        sh_with_path.set_var("PATH", new_path);

        let options = CargoOptions::default();
        options.run_cargo_deny(&sh_with_path).unwrap();

        assert!(temp_dir.path().join("offline_called").exists());
    }
}

#[derive(clap::Args, Debug, Clone, Default)]
pub struct FormatterOptions {
    #[arg(
        long,
        help = "reformat files files in the workspace with the code formatter"
    )]
    pub reformat: bool,
}

impl FormatterOptions {
    pub fn check_format(&self, sh: &xshell::Shell) -> anyhow::Result<()> {
        if self.reformat {
            cmd!(sh, "cargo fmt").run()?;
        } else {
            cmd!(sh, "cargo fmt --check").run()?;
        }
        Ok(())
    }
}
