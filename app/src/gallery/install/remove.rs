// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Revocation is one-way. Losing a race or failing to clean up a view
//! leaves the receipt for a retry and never restores the helper.
use super::super::LAUNCHER;
use super::{
    CONFLICT, Change, HELPER, IO, MARKER, Options, RECORD, Result, Value, backup_files,
    backup_root, change, check_dirs, cleanup_file, ensure, fs, keys, matches_record, owned, paths,
    read, sha256,
};
use std::path::Path;

fn revoke(home: &Path, name: &str, record: &Value, backup: Option<&Path>, dry: bool) -> Result<()> {
    check_dirs(home, name)?;
    let path = home.join(name);
    #[cfg(windows)]
    if name == HELPER && !dry && path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        cerebro_core::windows::wait_for_helper(&path)?;
    }
    let unchanged = match read(&path) {
        Ok(None) => return Ok(()),
        Ok(Some(bytes)) => sha256(&bytes).is_ok_and(|hash| matches_record(record, name, &hash)),
        Err(_) => false,
    };
    if dry {
        println!("Disable {name}");
    } else if unchanged && backup.is_none() {
        fs::remove_file(path).map_err(|_| IO)?;
    } else {
        // Preserve even a replaced symlink without following it. The backup
        // marker cannot enable a helper here because its home won't match.
        let root = match backup {
            Some(dir) => dir.to_owned(),
            None => backup_root(home)?,
        };
        let dest = root.join(name);
        ensure(dest.parent().ok_or(IO)?)?;
        fs::rename(path, &dest).map_err(|_| IO)?;
        if !unchanged {
            println!("Kept changed {name} at {}", dest.display());
        }
    }
    Ok(())
}

fn shortcuts(home: &Path, record: &Value, changes: &mut Vec<Change>) -> Result<()> {
    let Some(before) = read(&home.join("keys.json"))? else {
        return Ok(());
    };
    let after = keys(Some(&before), &mut record.clone(), super::KeyChange::Remove)?;
    change(changes, "keys.json", Some(before), after);
    Ok(())
}

pub(super) fn uninstall(
    home: &Path,
    options: &Options,
    record: &Value,
    old: Vec<u8>,
) -> Result<()> {
    if !owned(record, MARKER) || !owned(record, HELPER) {
        return Err(CONFLICT);
    }
    let backup = (options.backup && !options.dry)
        .then(|| backup_root(home))
        .transpose()?;
    for name in [MARKER, HELPER] {
        revoke(home, name, record, backup.as_deref(), options.dry)?;
    }
    let mut cleanup = Vec::new();
    for name in paths().chain([LAUNCHER]) {
        if let Some(file) = cleanup_file(home, record, name)? {
            cleanup.push(file);
        }
    }
    if record.get("addedKeys").is_some() && shortcuts(home, record, &mut cleanup).is_err() {
        println!(
            "Kept keys.json (changed or unreadable). Before reinstalling, review the layout:cerebro section for conflicts."
        );
    }
    change(&mut cleanup, RECORD, Some(old), None);
    if options.dry {
        for file in cleanup {
            let action = if file.after.is_some() {
                "Update"
            } else {
                "Remove"
            };
            println!("{action} {}", file.name);
        }
        return Ok(());
    }
    if let Some(dir) = backup {
        backup_files(&dir, &cleanup)?;
    }
    for file in cleanup {
        check_dirs(home, &file.name)?;
        if read(&home.join(&file.name))? != file.before {
            return Err("Files changed during removal. Run --uninstall-herdr again.");
        }
        file.apply(home, file.after.as_deref())?;
    }
    for path in paths().filter(|p| p.ends_with("/mod.json") && owned(record, p)) {
        if check_dirs(home, path).is_ok() {
            let _ = fs::remove_dir(home.join(path).parent().ok_or(IO)?);
        }
    }
    let _ = fs::remove_dir(home.join("private-room"));
    Ok(())
}
