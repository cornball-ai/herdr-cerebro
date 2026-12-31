// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Directory checks shared by the stock-profile installer and its helper.
use crate::{IO, Result};
use std::{os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy)]
pub enum Access {
    Stock,
    Private,
    // Older releases accepted readable (but never writable) data directories.
    Revoke,
}

#[derive(Clone, Copy)]
struct Owner {
    uid: u32,
    gid: u32,
}

#[cfg(not(target_os = "macos"))]
fn owner() -> Result<Owner> {
    let meta = std::fs::metadata("/proc/self").map_err(|_| IO)?;
    Ok(Owner {
        uid: meta.uid(),
        gid: meta.gid(),
    })
}

#[cfg(target_os = "macos")]
fn owner() -> Result<Owner> {
    // macOS has no procfs. Query the effective user, never $USER or
    // ownership of the directory we're about to validate.
    static OWNER: std::sync::OnceLock<Result<Owner>> = std::sync::OnceLock::new();
    *OWNER.get_or_init(|| {
        Ok(Owner {
            uid: system_id("-u")?,
            gid: system_id("-g")?,
        })
    })
}

#[cfg(any(test, target_os = "macos"))]
fn system_id(flag: &str) -> Result<u32> {
    use std::time::{Duration, Instant};
    let mut cmd = std::process::Command::new("/usr/bin/id");
    cmd.env_clear().arg(flag);
    let (ok, bytes) = crate::process::capture(cmd, 32, Instant::now() + Duration::from_secs(2))?;
    if !ok {
        return Err(IO);
    }
    std::str::from_utf8(&bytes)
        .map_err(|_| IO)?
        .trim()
        .parse()
        .map_err(|_| IO)
}

pub fn user_id() -> Result<u32> {
    Ok(owner()?.uid)
}

#[test]
fn numeric_system_identity_matches_the_desktop_user() -> Result<()> {
    let current = owner()?;
    assert_eq!(current.uid, system_id("-u")?);
    assert_eq!(current.gid, system_id("-g")?);
    Ok(())
}

// A 002 umask can leave Herdr's own folders at 775. Only accept group
// write behind an owner-only directory, on the same filesystem. A personal
// group name or an empty local membership list cannot establish privacy.
fn protected(path: &Path, owner: Owner, device: u64) -> bool {
    for parent in path.ancestors().skip(1) {
        let Ok(meta) = parent.symlink_metadata() else {
            return false;
        };
        if !meta.is_dir()
            || meta.uid() != owner.uid
            || meta.dev() != device
            || meta.mode() & 0o002 != 0
            || (meta.mode() & 0o020 != 0 && meta.gid() != owner.gid)
        {
            return false;
        }
        if meta.mode() & 0o777 == 0o700 {
            return true;
        }
    }
    false
}

/// Missing directories will be created owner-only by the installer.
/// A running helper must also read the activation file inside the directory.
pub fn check_dir(path: &Path, access: Access) -> Result<()> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(IO),
    };
    let owner = owner()?;
    if !meta.is_dir() || meta.uid() != owner.uid {
        return Err("Use a real Herdr directory you own.");
    }
    let mode = meta.mode() & 0o777;
    let allowed = match access {
        Access::Private => mode == 0o700,
        Access::Revoke => mode & 0o022 == 0,
        Access::Stock => {
            mode & 0o022 == 0
                || (mode & 0o002 == 0
                    && meta.gid() == owner.gid
                    && protected(path, owner, meta.dev()))
        }
    };
    if !allowed {
        eprintln!("Unsafe Herdr directory {} (mode {mode:o}).", path.display());
        return Err(match access {
            Access::Private => "Cerebro needs a private-room directory with mode 700.",
            _ => "Use a private Herdr profile. Cerebro leaves directory permissions unchanged.",
        });
    }
    Ok(())
}
