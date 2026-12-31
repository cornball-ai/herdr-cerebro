// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local files used for the desktop handoff. Inspect the actual handle,
//! including the volume and file ID, before trusting a selection.
use crate::{IO, Result};
use std::{
    fs::{self, File},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
};
use winapi_util::file;

// Keep the Win32 interface private and the rest of the crate safe Rust.
#[allow(unsafe_code)]
mod native;
pub use native::{desktop_open, isolate_worker_pipes};

pub mod gallery {
    use super::*;

    pub enum Access {
        Stock,
        Private,
        Revoke,
    }

    // All three must be private. There is no legacy Windows profile.
    pub fn check_dir(path: &Path, _: Access) -> Result<()> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(IO),
            Ok(_) => private_directory(path),
        }
    }
}

const PRIVATE: &str = "Choose a local Windows folder owned by your account and private to it.";

pub fn private_directory(path: &Path) -> Result<()> {
    directory(path)?;
    let dir = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE | BACKUP_SEMANTICS)
        .open(path)
        .map_err(|_| PRIVATE)?;
    let meta = dir.metadata().map_err(|_| PRIVATE)?;
    if !meta.is_dir() || !ordinary(&meta) || !native::private(&dir) {
        return Err(PRIVATE);
    }
    Ok(())
}

// Reject junctions before resolving short names, drive case and separators.
// Keep the regular drive path Herdr uses, without Rust's verbatim prefix.
pub fn profile(path: &Path) -> Result<PathBuf> {
    if !local(path) {
        return Err(IO);
    }
    for parent in path.ancestors() {
        directory(parent)?;
    }
    let resolved = path.canonicalize().map_err(|_| IO)?;
    let text = resolved.to_str().ok_or(IO)?;
    let normal = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
    directory(&normal)?;
    Ok(normal)
}

pub fn private_file(path: &Path) -> Result<()> {
    if native::private(&open_regular(path)?) {
        Ok(())
    } else {
        Err(PRIVATE)
    }
}

// Serialize changes without denying Windows write access to the directory
// when MoveFileEx replaces keys.json. Never open or remove an existing file.
pub fn profile_lock(path: &Path) -> Result<File> {
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(OPEN_REPARSE | DELETE_ON_CLOSE)
        .open(path.join(".cerebro-install.lock"))
        .map_err(|_| "Cannot acquire .cerebro-install.lock. Close other installers and check the Herdr profile.")
}

#[test]
fn lock_excludes_writers_but_allows_atomic_replacement() -> Result<()> {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).map_err(|_| IO)?;
    let keys = dir.join("keys.json");
    let lock = profile_lock(&dir)?;
    assert!(profile_lock(&dir).is_err());
    crate::write(&keys, b"old", 0o600)?;
    crate::write(&keys, b"new", 0o600)?;
    assert_eq!(fs::read(&keys).map_err(|_| IO)?, b"new");
    drop(lock);
    drop(profile_lock(&dir)?);
    let occupied = dir.join(".cerebro-install.lock");
    fs::write(&occupied, b"keep").map_err(|_| IO)?;
    assert!(profile_lock(&dir).is_err());
    assert_eq!(fs::read(&occupied).map_err(|_| IO)?, b"keep");
    fs::remove_dir_all(dir).map_err(|_| IO)
}

// The installer has removed the activation marker. An idle worker notices
// within one second. Never kill a process with an active call or upload.
pub fn wait_for_helper(path: &Path) -> Result<()> {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    loop {
        match File::options()
            .write(true)
            .custom_flags(OPEN_REPARSE)
            .open(path)
        {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if start.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return Err("Close Herdr and finish any calls or transfers, then try again."),
        }
    }
}

const BACKUP_SEMANTICS: u32 = 0x0200_0000;

const REPARSE: u32 = 0x400;
const OPEN_REPARSE: u32 = 0x0020_0000;

pub fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path.components().all(|c| match c {
            Component::ParentDir => false,
            Component::Normal(s) => !s.as_encoded_bytes().contains(&b':'),
            _ => true,
        })
}

pub fn ordinary(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & REPARSE == 0
}

pub fn directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|_| IO)?;
    if local(path) && meta.is_dir() && ordinary(&meta) {
        Ok(())
    } else {
        Err(IO)
    }
}

pub fn open_regular(path: &Path) -> Result<File> {
    if !local(path) {
        return Err(IO);
    }
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE)
        .open(path)
        .map_err(|_| IO)?;
    identity(&file)?;
    Ok(file)
}

pub fn identity(handle: &File) -> Result<String> {
    let meta = handle.metadata().map_err(|_| IO)?;
    if !meta.is_file() || !ordinary(&meta) || !file::typ(handle).is_ok_and(|ty| ty.is_disk()) {
        return Err(IO);
    }
    let info = file::information(handle).map_err(|_| IO)?;
    if info.number_of_links() != 1 || info.file_index() == 0 {
        return Err(IO);
    }
    Ok(format!(
        "{}:{}:{}:{}:{}",
        info.volume_serial_number(),
        info.file_index(),
        info.file_size(),
        info.creation_time().ok_or(IO)?,
        info.last_write_time().ok_or(IO)?
    ))
}

#[test]
fn local_paths_exclude_devices_shares_and_alternate_streams() {
    assert!(local(Path::new(r"C:\Users\Example Name\a.txt")));
    for bad in [
        r"\\server\share\file",
        r"\\.\pipe\other",
        r"C:\foo.txt:bar",
        r"..\foo",
        r"C:\dir\..\other",
    ] {
        assert!(!local(Path::new(bad)));
    }
}
