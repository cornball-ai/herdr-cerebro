// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Directory checks shared by the stock-profile installer and its helper.
use crate::{IO, Result};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy)]
pub enum Access {
    Stock,
    Private,
    // Older releases accepted readable (but never writable) data directories.
    Revoke,
}

// A 002 umask can leave Herdr's own folders at 775. Only accept group
// write behind an owner-only directory, on the same filesystem. A personal
// group name or an empty local membership list cannot establish privacy.
fn protected(path: &Path, owner: &fs::Metadata, device: u64) -> bool {
    for parent in path.ancestors().skip(1) {
        let Ok(meta) = parent.symlink_metadata() else {
            return false;
        };
        if !meta.is_dir()
            || meta.uid() != owner.uid()
            || meta.dev() != device
            || meta.mode() & 0o002 != 0
            || (meta.mode() & 0o020 != 0 && meta.gid() != owner.gid())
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
    let owner = fs::metadata("/proc/self").map_err(|_| IO)?;
    if !meta.is_dir() || meta.uid() != owner.uid() {
        return Err("Use a real Herdr directory you own.");
    }
    let mode = meta.mode() & 0o777;
    let allowed = match access {
        Access::Private => mode == 0o700,
        Access::Revoke => mode & 0o022 == 0,
        Access::Stock => {
            mode & 0o022 == 0
                || (mode & 0o002 == 0
                    && meta.gid() == owner.gid()
                    && protected(path, &owner, meta.dev()))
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
