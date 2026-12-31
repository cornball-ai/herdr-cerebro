// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Matrix account, room and call services for the stock Herdr mods.
#[cfg(target_os = "linux")]
use cerebro_core::clipboard;
use cerebro_core::{IO, Result, app_home, draft, ensure, files, read_json, save, write};

mod auth;
mod avatars;
#[cfg(feature = "calls")]
mod call_video;
#[cfg(feature = "calls")]
mod calls;
#[path = "calls/captions.rs"]
mod captions;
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

fn now_ms() -> u64 {
    u64::from(matrix_sdk::ruma::MilliSecondsSinceUnixEpoch::now().0)
}

// Callers validate an HTTPS sign-in URL, a saved PDF or its Downloads folder.
// Pass one argument to the desktop opener, never a shell command.
#[cfg(windows)]
use cerebro_core::windows::desktop_open;
#[cfg(unix)]
fn desktop_open(target: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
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
