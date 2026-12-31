// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Linux file-manager entry point for the side-by-side desktop preview.
use std::env;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

unsafe extern "C" {
    fn umask(mask: u32) -> u32;
}

fn main() -> io::Result<()> {
    // SAFETY: this single-threaded launcher sets the child process's file creation mask.
    unsafe { umask(0o077) };
    let executable = env::current_exe()?;
    let bundle = executable
        .parent()
        .ok_or_else(|| io::Error::other("Missing preview folder"))?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| io::Error::other("Missing user configuration directory"))?;
    let workspace = config.join("cerebro-rust-preview/workspace");
    fs::create_dir_all(&workspace)?;
    let bin = bundle.join("bin");
    Err(Command::new(bin.join("chat"))
        .arg("--cerebro")
        .env("CEREBRO_RUST_PREVIEW", "1")
        .env("HERDR_APP_HOME", workspace)
        .env("HC_SESSION", "cerebro-rust-preview")
        .env("HERDR_APP_NO_UPDATE", "1")
        .env("HERDR_CORE_DIRS", &bin)
        .env("TWAYBLADE_HERDR", "1")
        .env(
            "TWAYBLADE_HERDR_KEYRING",
            "1ee8712d-9619-4213-952f-afcff701fe8b",
        )
        .env("CEREBRO_SESSION_HELPER", bin.join("cerebelo"))
        .env_remove("CEREBRO_LAB_BINDING")
        .env_remove("CEREBRO_LAB_NATIVE")
        .exec())
}
