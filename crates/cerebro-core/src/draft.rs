// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Result;
use serde_json::{Value, json};
#[cfg(unix)]
use std::{
    env,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
const IO: &str = "Could not read the private draft.";
#[cfg(all(unix, not(target_os = "macos")))]
const RUNTIME: &str = "Cerebro needs a private desktop runtime directory. Check XDG_RUNTIME_DIR.";
#[cfg(target_os = "macos")]
const RUNTIME: &str = "Cerebro needs your private macOS temporary directory. Check TMPDIR.";
const PRIVATE: &str = "Could not open a private Cerebro folder in the desktop runtime directory.";

#[cfg(windows)]
pub fn runtime() -> Result<PathBuf> {
    // Use the per-user known folder, never an inherited shared TMP or TEMP.
    let base = directories::BaseDirs::new().ok_or(PRIVATE)?;
    let root = base.data_local_dir();
    crate::windows::private_directory(root).map_err(|_| PRIVATE)?;
    let dir = root.join("CerebroRun");
    crate::ensure(&dir)?;
    crate::windows::private_directory(&dir).map_err(|_| PRIVATE)?;
    Ok(dir)
}

#[cfg(unix)]
pub fn runtime() -> Result<PathBuf> {
    #[cfg(not(target_os = "macos"))]
    let root = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or("XDG_RUNTIME_DIR is missing. Open Cerebro from your desktop session.")?;
    #[cfg(target_os = "macos")]
    let root = env::temp_dir();
    private_dir(&root)
}

#[cfg(unix)]
fn owned_mode(dir: &Path, uid: u32) -> Option<u32> {
    let meta = dir.symlink_metadata().ok()?;
    (meta.is_dir() && meta.uid() == uid).then_some(meta.mode() & 0o777)
}

#[cfg(unix)]
fn private_dir(root: &Path) -> Result<PathBuf> {
    let uid = crate::gallery::user_id().map_err(|_| RUNTIME)?;
    if !root.is_absolute() || owned_mode(root, uid) != Some(0o700) {
        return Err(RUNTIME);
    }
    // Leave a pre-existing shared directory and its contents untouched.
    // Concurrent helpers must agree on one private directory for the worker.
    for name in ["cerebro", "cerebro-private"] {
        let dir = root.join(name);
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(PRIVATE);
        }
        if owned_mode(&dir, uid).ok_or(PRIVATE)? == 0o700 {
            return Ok(dir);
        }
    }
    Err(PRIVATE)
}

pub fn ticket() -> Result<Value> {
    expire();
    Ok(json!({"dir":runtime()?,"id":Uuid::new_v4()}))
}

// Herdr exec has no stdin. Pass the body through a create-only temporary file
// in the private desktop runtime directory. Unlink it before sending.
pub fn take_body(id: &str) -> Result<Value> {
    let key = Uuid::parse_str(id).map_err(|_| IO)?;
    take(&runtime()?, key)
}

fn take(root: &std::path::Path, key: Uuid) -> Result<Value> {
    serde_json::from_slice(&take_bytes(root, key, 80_000)?).map_err(|_| IO)
}

// Script files use the same single-use channel, with Herdr's 1 MiB text limit.
pub fn take_script(id: &str) -> Result<Vec<u8>> {
    take_bytes(
        &runtime()?,
        Uuid::parse_str(id).map_err(|_| IO)?,
        1024 * 1024,
    )
}

fn take_bytes(root: &Path, key: Uuid, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let path = root.join(format!("{key}.draft"));
    #[cfg(unix)]
    let f = {
        let meta = fs::symlink_metadata(&path).map_err(|_| IO)?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(IO);
        }
        fs::File::open(&path).map_err(|_| IO)?
    };
    #[cfg(windows)]
    let f = crate::windows::open_regular(&path).map_err(|_| IO)?;
    fs::remove_file(&path).map_err(|_| IO)?;
    let mut bytes = Vec::new();
    f.take(limit + 1).read_to_end(&mut bytes).map_err(|_| IO)?;
    if bytes.len() as u64 > limit {
        return Err("Message is too long.");
    }
    Ok(bytes)
}
pub fn expire() {
    if let Ok(dir) = runtime().and_then(|dir| fs::read_dir(dir).map_err(|_| IO)) {
        for item in dir.flatten() {
            let p = item.path();
            #[cfg(windows)]
            let stale_control = false;
            #[cfg(unix)]
            let stale_control = item.file_type().is_ok_and(|kind| kind.is_socket())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| {
                        s.strip_prefix("play-")
                            .or_else(|| s.strip_prefix("record-"))
                    })
                    .is_some_and(|s| Uuid::parse_str(s).is_ok());
            if (stale_control
                || (p.extension().is_some_and(|s| s == "draft")
                    && p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| Uuid::parse_str(s).is_ok())))
                && item
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d.as_secs() > if stale_control { 86400 } else { 60 })
            {
                let _ = fs::remove_file(p);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn drafts_are_private_and_single_use() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = env::temp_dir().join(Uuid::new_v4().to_string());
    crate::ensure(&root)?;
    let dir = private_dir(&root)?;
    assert_eq!(dir, root.join("cerebro"));
    let key = Uuid::new_v4();
    let path = dir.join(format!("{key}.draft"));
    crate::save(&path, &json!({"text":"draft"}))?;
    assert_eq!(take(&dir, key)?["text"], "draft");
    assert!(take(&dir, key).is_err());
    let source = vec![b'x'; 1024 * 1024];
    crate::write(&path, &source, 0o600)?;
    assert_eq!(take_bytes(&dir, key, 1024 * 1024)?, source);
    crate::write(&path, &source, 0o600)?;
    assert!(take(&dir, key).is_err());
    assert!(!path.exists());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).map_err(|_| IO)?;
    assert!(private_dir(&root).is_err());
    fs::remove_dir(dir).map_err(|_| IO)?;
    fs::remove_dir(root).map_err(|_| IO)
}

#[cfg(unix)]
#[test]
fn shared_directory_is_left_alone() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = env::temp_dir().join(Uuid::new_v4().to_string());
    let old = root.join("cerebro");
    let alternate = root.join("cerebro-private");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&old)?;
    fs::set_permissions(&old, fs::Permissions::from_mode(0o775))?;
    fs::write(old.join("worker.lock"), "existing")?;
    for _ in 0..2 {
        assert_eq!(private_dir(&root), Ok(alternate.clone()));
    }
    assert_eq!(alternate.symlink_metadata()?.mode() & 0o777, 0o700);
    assert_eq!(old.symlink_metadata()?.mode() & 0o777, 0o775);
    assert_eq!(fs::read(old.join("worker.lock"))?, b"existing");
    fs::set_permissions(&alternate, fs::Permissions::from_mode(0o755))?;
    assert_eq!(private_dir(&root), Err(PRIVATE));
    fs::remove_dir_all(root)
}

#[cfg(unix)]
#[test]
fn never_follow_runtime_links_or_create_under_a_shared_parent() -> std::io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = env::temp_dir().join(Uuid::new_v4().to_string());
    let old = root.join("cerebro");
    let other = root.join("other");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&other)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755))?;
    assert_eq!(private_dir(&root), Err(RUNTIME));
    assert!(!old.try_exists()?);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    symlink(&other, &old)?;
    assert_eq!(private_dir(&old), Err(RUNTIME));
    assert_eq!(private_dir(&root), Err(PRIVATE));
    fs::remove_file(&old)?;
    fs::create_dir(&old)?;
    fs::set_permissions(&old, fs::Permissions::from_mode(0o775))?;
    symlink(&other, root.join("cerebro-private"))?;
    assert_eq!(private_dir(&root), Err(PRIVATE));
    assert!(fs::read_dir(&other)?.next().is_none());
    fs::remove_dir_all(root)
}
