// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Native Linux file-manager entry point for the stock Herdr App bundle.
#![deny(unsafe_code, unused_must_use)]

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

mod session;

#[allow(unsafe_code)]
fn private_files() {
    unsafe extern "C" {
        fn umask(mask: u32) -> u32;
    }
    // SAFETY: Set the Linux file creation mask before creating files or threads.
    unsafe { umask(0o077) };
}

fn seed_keys(bundle: &Path, profile: &Path) -> io::Result<()> {
    let keys = profile.join("keys.json");
    if keys.try_exists()? {
        return Ok(());
    }
    let defaults = fs::read(bundle.join("keys.json"))?;
    match OpenOptions::new().write(true).create_new(true).open(keys) {
        Ok(mut file) => file.write_all(&defaults),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

// A profile can stay attached to an existing Core across bundle upgrades.
// Never inherit a session from the terminal that happened to start the app.
fn core_session(profile: &Path) -> io::Result<String> {
    let path = profile.join("core-session");
    let invalid = || io::Error::other("Invalid Core session in the Cerebro profile");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok("cerebro".into()),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() || m.len() > 128 => return Err(invalid()),
        Ok(_) => {}
    }
    let text = fs::read_to_string(path)?;
    let name = text.trim_end_matches(['\r', '\n']);
    if !session::valid(name) {
        return Err(invalid());
    }
    Ok(name.into())
}

fn main() -> io::Result<()> {
    private_files();
    let executable = env::current_exe()?;
    let bundle = executable
        .parent()
        .ok_or_else(|| io::Error::other("Missing Cerebro folder"))?;
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Missing home directory"))?;
    let profile = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("cerebro/herdr");
    fs::create_dir_all(&profile)?;
    let session = core_session(&profile)?;
    seed_keys(bundle, &profile)?;

    let path = env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let paths = std::iter::once(bundle.join("bin"))
        .filter(|dir| dir.is_dir())
        .chain(std::iter::once(home.join(".local/bin")))
        .chain(env::split_paths(&path).filter(|dir| dir.is_absolute()));
    let bundled = bundle.join("herdr-app");
    let (app, search) = if bundled.is_dir() {
        (
            bundled.join("herdr-app"),
            env::join_paths(std::iter::once(bundle.join("core")).chain(paths)),
        )
    } else {
        (PathBuf::from("herdr-app"), env::join_paths(paths))
    };
    Err(Command::new(app)
        .args(env::args_os().skip(1))
        .env("PATH", search.map_err(io::Error::other)?)
        .env("HERDR_APP_HOME", profile)
        .env("HC_SESSION", session)
        .env("HERDR_APP_NO_UPDATE", "1")
        .env("HERDR_TELEMETRY", "0")
        .exec())
}
