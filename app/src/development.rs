// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Re-exec so the launcher, Herdr, Core, mods and reader inherit the same test home.
use crate::{IO, Result, ensure};
use std::os::unix::{fs::MetadataExt, process::CommandExt};
use std::{env, fs, path::PathBuf, process::Command};

fn private(path: PathBuf) -> Result<PathBuf> {
    ensure(&path)?;
    let meta = path.symlink_metadata().map_err(|_| IO)?;
    let owner = fs::metadata("/proc/self").map_err(|_| IO)?.uid();
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o077 != 0 {
        return Err("The Cerebro development folder must be private and owned by this user.");
    }
    Ok(path)
}

fn absolute(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn start(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut command = Command::new(env::current_exe().map_err(|_| IO)?);
    match (args.next().as_deref(), args.next()) {
        (Some("--install"), None) => {
            command.arg("--install");
        }
        (None, None) => {}
        _ => return Err("Usage: cerebro --dev [--install]"),
    }
    let home = absolute("HOME").ok_or(IO)?;
    let runtime = absolute("XDG_RUNTIME_DIR").ok_or("Run --dev from a desktop session.")?;
    let data = absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
    let root = private(data.join("cerebro-development"))?;
    let run = private(runtime.join("cerebro-dev"))?;
    desktop_runtime(&mut command, &run);
    if env::var_os("XAUTHORITY").is_none() {
        command.env("XAUTHORITY", home.join(".Xauthority"));
    }
    let path = env::var_os("PATH").ok_or(IO)?;
    let bins = std::iter::once(home.join(".local/bin")).chain(env::split_paths(&path));
    command
        .env("PATH", env::join_paths(bins).map_err(|_| IO)?)
        .env("CEREBRO_DEVELOPMENT", &root)
        .env("HOME", private(root.join("home"))?)
        .env("XDG_CONFIG_HOME", private(root.join("config"))?)
        .env("XDG_STATE_HOME", private(root.join("state"))?)
        .env("XDG_DATA_HOME", private(root.join("data"))?)
        .env("XDG_CACHE_HOME", private(root.join("cache"))?)
        .env_remove("HERDR_APP_HOME");
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"HC_") {
            command.env_remove(key);
        }
    }
    eprintln!("Cerebro development profile in {}", root.display());
    let _ = command.exec();
    Err("Could not start Cerebro in the development profile.")
}

// Preserve the display and session bus, but keep Core and worker sockets separate.
pub fn desktop_runtime(command: &mut Command, run: &std::path::Path) {
    command.env("XDG_RUNTIME_DIR", run);
    let Some(runtime) = absolute("XDG_RUNTIME_DIR") else {
        return;
    };
    if let Some(display) = env::var_os("WAYLAND_DISPLAY") {
        command.env("WAYLAND_DISPLAY", runtime.join(display));
    } else if runtime.join("wayland-0").exists() {
        command.env("WAYLAND_DISPLAY", runtime.join("wayland-0"));
    }
    if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() && runtime.join("bus").exists() {
        command.env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", runtime.join("bus").display()),
        );
    }
    if env::var_os("PULSE_SERVER").is_none() && runtime.join("pulse/native").exists() {
        command.env(
            "PULSE_SERVER",
            format!("unix:{}", runtime.join("pulse/native").display()),
        );
    }
    if env::var_os("PIPEWIRE_RUNTIME_DIR").is_none() {
        command.env("PIPEWIRE_RUNTIME_DIR", runtime);
    }
}
