// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Services shared by Matrix, Agent Chat and replide.
#![cfg_attr(not(windows), forbid(unsafe_code))]
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub mod audio;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub mod clipboard;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub mod dictate;
pub mod draft;
#[cfg(feature = "desktop")]
pub mod files;
#[cfg(unix)]
pub mod gallery;
#[cfg(windows)]
pub use windows::gallery;
#[cfg(feature = "desktop")]
pub mod herdr;
#[cfg(feature = "desktop")]
pub mod images;
#[cfg(feature = "desktop")]
pub mod microphone;
pub mod process;
#[cfg(feature = "terminal")]
pub mod terminal;
#[cfg(windows)]
pub mod windows;

use directories::BaseDirs;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, &'static str>;
pub const IO: &str = "Could not read or save the private settings.";

// The bundled Linux edition needs a launcher. A stock desktop install only
// needs a stable reference to the package containing the agent binaries.
pub fn package_entry() -> &'static str {
    if cfg!(windows) {
        "cerebro.exe"
    } else if cfg!(target_os = "macos") {
        "cerebro"
    } else {
        "open"
    }
}

/// A helper installed under a stock Herdr profile belongs to that profile.
/// Ignore shell overrides for ordinary managed launches and standalone tools.
pub fn gallery_home() -> Result<Option<PathBuf>> {
    // The worker can outlive an upgrade. Linux appends " (deleted)" to the
    // path of a replaced executable. Never let that redirect a running
    // Gallery worker into the managed profile.
    static PROFILE: std::sync::OnceLock<Result<Option<PathBuf>>> = std::sync::OnceLock::new();
    PROFILE.get_or_init(resolve_gallery).clone()
}

fn resolve_gallery() -> Result<Option<PathBuf>> {
    let exe = std::env::current_exe().map_err(|_| IO)?;
    if exe.ends_with("private-room/helper (deleted)") {
        return Err(IO);
    }
    if !exe.ends_with(format!(
        "private-room/helper{}",
        std::env::consts::EXE_SUFFIX
    )) {
        return Ok(None);
    }
    let home = exe.parent().and_then(Path::parent).ok_or(IO)?;
    #[cfg(windows)]
    let normalized = windows::profile(home)?;
    #[cfg(windows)]
    let home = normalized.as_path();
    let managed = managed_home()?;
    if home == managed
        || managed
            .canonicalize()
            .is_ok_and(|p| home.canonicalize().is_ok_and(|actual| actual == p))
    {
        return Ok(None);
    }
    check_marker(home)?;
    Ok(Some(home.to_owned()))
}

// Cache the profile directory, never its continued authorization. An idle
// Matrix worker can outlive both Herdr and the installed helper on disk.
pub fn check_activation() -> Result<()> {
    if let Some(home) = gallery_home()? {
        check_marker(&home)?;
    }
    Ok(())
}

fn check_marker(home: &Path) -> Result<()> {
    gallery::check_dir(home, gallery::Access::Stock)?;
    let private = home.join("private-room");
    gallery::check_dir(&private, gallery::Access::Private)?;
    let receipt = private.join("gallery.json");
    #[cfg(windows)]
    windows::open_regular(&receipt)?;
    if !receipt.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(IO);
    }
    let value: Value = read_json(&receipt)?;
    if value["home"].as_str() != Some(home.to_str().ok_or(IO)?) {
        return Err("Reinstall Cerebro for this Herdr profile.");
    }
    Ok(())
}

pub fn app_home() -> Result<PathBuf> {
    match gallery_home()? {
        Some(home) => Ok(home),
        None => managed_home(),
    }
}

fn managed_home() -> Result<PathBuf> {
    BaseDirs::new()
        .map(|b| b.config_dir().join("cerebro/herdr"))
        .ok_or(if cfg!(windows) {
            "Windows could not locate your user profile and AppData folders."
        } else {
            IO
        })
}
pub fn ensure(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(dir).map_err(|_| IO)
}
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&fs::read(path).map_err(|_| IO)?).map_err(|_| IO)
}
pub fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let tmp = path.with_extension(uuid::Uuid::new_v4().to_string());
    let mut options = File::options();
    #[cfg(unix)]
    options.mode(mode);
    #[cfg(windows)]
    let _ = mode; // Windows inherits the parent directory's permissions.
    let mut file = options
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| IO)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|_| IO)
}
pub fn save<T: Serialize>(path: &Path, data: &T) -> Result<()> {
    write(path, &serde_json::to_vec(data).map_err(|_| IO)?, 0o600)
}

/// Statuses accepted in a local transcript and its Matrix mirror.
pub fn tool_status(value: &Value) -> Option<&'static str> {
    match value.as_str()? {
        "completed" | "succeeded" => Some("completed"),
        "failed" => Some("failed"),
        "in_progress" | "running" => Some("running"),
        "pending" => Some("pending"),
        "cancelled" | "canceled" => Some("cancelled"),
        _ => None,
    }
}

/// Shared composer operations run without a Matrix account or an agent session.
#[cfg(feature = "desktop")]
pub fn composer(action: &str, arg: Option<&str>) -> Result<Value> {
    #[cfg(windows)]
    if matches!(action, "--ticket" | "--file") && gallery_home()?.is_none() {
        return Err("Use Terminal to reply on this desktop.");
    }
    match action {
        "--ticket" => draft::ticket(),
        #[cfg(target_os = "linux")]
        "--dictate" | "--mic-finish" | "--mic-pulse" | "--mic-cancel" => {
            dictate::action(action, arg)
        }
        #[cfg(target_os = "linux")]
        "--paste-image" => clipboard::paste(),
        #[cfg(not(target_os = "linux"))]
        "--paste-image" => Err("Use + to attach an image on this desktop."),
        #[cfg(target_os = "linux")]
        "--discard-paste" => clipboard::discard(arg),
        "--file" => files::pick(arg),
        _ => Err("This command is unavailable in this build."),
    }
}

#[test]
fn failed_replace_removes_only_its_temp_file() -> std::io::Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root)?;
    fs::create_dir(root.join("target"))?;
    assert!(write(&root.join("target"), b"private", 0o600).is_err());
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    fs::remove_dir(root.join("target"))?;
    fs::remove_dir(root)
}
