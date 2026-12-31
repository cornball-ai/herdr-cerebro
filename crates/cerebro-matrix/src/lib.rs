// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Matrix account, room and call services for the stock Herdr mods.
#[cfg(target_os = "linux")]
use cerebro_core::clipboard;
use cerebro_core::{IO, Result, app_home, draft, ensure, files, read_json, save, write};

mod auth;
mod avatars;
mod call_video;
mod calls;
mod create;
mod download;
mod edits;
mod history;
pub mod launch;
mod media;
#[cfg(feature = "mirror")]
pub mod mirror;
#[cfg(target_os = "linux")]
mod player;
mod room_settings;
pub mod service;
mod settings;
mod speakers;
mod verification;

// Callers validate an HTTPS sign-in URL, a saved PDF or its Downloads folder.
// Pass one argument to the desktop opener, never a shell command.
fn desktop_open(target: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    #[cfg(windows)]
    let program = {
        let root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .filter(|root| cerebro_core::windows::local(root))
            .ok_or(std::io::ErrorKind::NotFound)?;
        root.join("explorer.exe")
    };
    #[cfg(unix)]
    let program = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
