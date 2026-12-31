// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Validate the entire fixed inventory before writing. A receipt is evidence
//! of ownership only for names we ship. It can never supply a removal path.
mod remove;

use super::{
    IO, MARKER, Options, Result,
    files::{self, VERSION},
};
use crate::{ensure, write};
use cerebro_core::process::sha256;
use serde_json::{Value, json};
use std::{env, fs, path::Path, time::SystemTime};

const CONFLICT: &str =
    "A local edit or name collision prevents installation. Kept the existing files.";
const KEYS: &str = "Could not safely edit layout:cerebro. Check your Herdr keys.json.";
const SECTION: &str = "layout:cerebro";
#[cfg(unix)]
const HELPER: &str = "private-room/helper";
#[cfg(windows)]
const HELPER: &str = "private-room/helper.exe";
const RECORD: &str = "private-room/gallery-files.json";

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => {
            #[cfg(windows)]
            {
                use std::io::Read;
                let mut data = Vec::new();
                cerebro_core::windows::open_regular(path)
                    .map_err(|_| "Could not verify a Herdr file. Check its permissions and links.")?
                    .read_to_end(&mut data)
                    .map_err(|_| "Could not read the existing Herdr file.")?;
                Ok(Some(data))
            }
            #[cfg(unix)]
            fs::read(path).map(Some).map_err(|_| IO)
        }
        _ => {
            eprintln!("Unsafe path {}", path.display());
            Err(crate::assets::UNSAFE)
        }
    }
}

fn check_dirs(home: &Path, key: &str) -> Result<()> {
    let mut dir = home.to_owned();
    for part in Path::new(key).parent().ok_or(IO)? {
        dir.push(part);
        super::check_dir(&dir, super::Access::Stock)?;
    }
    Ok(())
}

enum KeyChange {
    Install,
    Upgrade,
    Remove,
}

// Splice one scoped section. Undo only that exact insertion, leaving the
// original formatting and unrelated edits intact. No private key file copy.
fn keys(before: Option<&[u8]>, state: &mut Value, op: KeyChange) -> Result<Option<Vec<u8>>> {
    let text = std::str::from_utf8(before.unwrap_or(b"{}")).map_err(|_| KEYS)?;
    let mut value: Value = serde_json::from_str(text).map_err(|_| KEYS)?;
    let root = value.as_object_mut().ok_or(KEYS)?;
    let section = files::keys()?;
    if matches!(op, KeyChange::Remove) {
        let Some(owned) = state.get("addedKeys") else {
            return Ok(before.map(Vec::from));
        };
        if root.remove(SECTION).as_ref() != Some(owned) {
            return Err(KEYS);
        }
        let comma = if root.is_empty() { "" } else { "," };
        let insert = format!("\n  \"{SECTION}\": {owned}{comma}");
        let stripped = text.replacen(&insert, "", 1);
        if serde_json::from_str::<Value>(&stripped).map_err(|_| KEYS)? != value {
            return Err(KEYS);
        }
        if state["createdKeys"] == true && stripped == "{}" {
            return Ok(None);
        }
        return Ok(Some(stripped.into_bytes()));
    }
    if let Some(existing) = root.get(SECTION) {
        if existing != &section && state.get("addedKeys").is_none() {
            return Err(KEYS);
        }
        return Ok(before.map(Vec::from));
    }
    if matches!(op, KeyChange::Upgrade) {
        // Removing the section (or the whole file) opts out. Relinquish
        // ownership in both the pending and completed upgrade receipts.
        let map = state.as_object_mut().ok_or(IO)?;
        map.remove("addedKeys");
        map.remove("createdKeys");
        return Ok(before.map(Vec::from));
    }
    let rest = text.trim_start().strip_prefix('{').ok_or(KEYS)?;
    let comma = if root.is_empty() { "" } else { "," };
    let mut result = text.to_owned();
    result.insert_str(
        text.len() - rest.len(),
        &format!("\n  \"{SECTION}\": {section}{comma}"),
    );
    root.insert(SECTION.into(), section);
    if serde_json::from_str::<Value>(&result).map_err(|_| KEYS)? != value {
        return Err(KEYS);
    }
    state["createdKeys"] = json!(before.is_none());
    state["addedKeys"] = value[SECTION].take();
    Ok(Some(result.into_bytes()))
}

struct Change {
    name: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

impl Change {
    fn apply(&self, home: &Path, data: Option<&[u8]>) -> Result<()> {
        check_dirs(home, &self.name)?;
        let path = home.join(&self.name);
        if let Some(data) = data {
            let parent = path.parent().ok_or(IO)?;
            ensure(parent).map_err(|_| "Cannot create a Herdr installation folder.")?;
            if self.name.starts_with("private-room/") {
                super::check_dir(parent, super::Access::Private)?;
            }
            write(&path, data, if self.name == HELPER { 0o700 } else { 0o600 })
                .map_err(|_| "Cannot save a Herdr installation file.")
        } else {
            fs::remove_file(path).map_err(|_| IO)
        }
    }
}

fn backup_root(home: &Path) -> Result<std::path::PathBuf> {
    #[cfg(unix)]
    use std::os::unix::fs::DirBuilderExt;
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| IO)?;
    let path = home.join(format!("cerebro-backup-{}", time.as_nanos()));
    #[cfg(unix)]
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|_| IO)?;
    #[cfg(windows)]
    fs::create_dir(&path).map_err(|_| IO)?;
    super::check_dir(&path, super::Access::Private)?;
    Ok(path)
}

fn backup(home: &Path, changes: &[Change]) -> Result<()> {
    let path = backup_root(home)?;
    backup_files(&path, changes)
}

fn backup_files(path: &Path, changes: &[Change]) -> Result<()> {
    // A plan can write the same path twice. Back up only the initial contents.
    let mut seen = std::collections::BTreeSet::new();
    for change in changes {
        if seen.insert(&change.name)
            && let Some(old) = &change.before
        {
            change.apply(path, Some(old))?;
        }
    }
    println!("Saved previous files in {}", path.display());
    Ok(())
}

fn commit(home: &Path, changes: &[Change]) -> Result<()> {
    for (i, change) in changes.iter().enumerate() {
        let operation = || {
            check_dirs(home, &change.name)?;
            #[cfg(windows)]
            if change.name == HELPER && change.before.is_some() {
                cerebro_core::windows::wait_for_helper(&home.join(HELPER))?;
            }
            if read(&home.join(&change.name))? != change.before {
                return Err(CONFLICT);
            }
            change.apply(home, change.after.as_deref())
        };
        if let Err(e) = operation() {
            eprintln!("Installation failed at {}. {e}", change.name);
            for undo in changes[..i].iter().rev() {
                check_dirs(home, &undo.name)?;
                if read(&home.join(&undo.name))? == undo.after {
                    undo.apply(home, undo.before.as_deref())?;
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

fn change(changes: &mut Vec<Change>, name: &str, before: Option<Vec<u8>>, after: Option<Vec<u8>>) {
    if before != after {
        changes.push(Change {
            name: name.into(),
            before,
            after,
        });
    }
}

// These names come from the build. A receipt alone never supplies a path.
fn paths() -> impl Iterator<Item = &'static str> {
    include_str!("../../gallery/paths.txt")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
}

fn matches_record(record: &Value, name: &str, hash: &str) -> bool {
    record["files"][name] == hash || record["previous"][name] == hash
}

fn owned(record: &Value, name: &str) -> bool {
    record["files"][name].is_string() || record["previous"][name].is_string()
}

// A displaced view can have personal edits. Keep those edits, and drop the
// claim on the file. A future install cannot mistake it for shipped content.
fn cleanup_file(home: &Path, record: &Value, name: &str) -> Result<Option<Change>> {
    if !owned(record, name) {
        return Ok(None);
    }
    if check_dirs(home, name).is_err() {
        println!("Kept {name} (unsafe directory)");
        return Ok(None);
    }
    let bytes = match read(&home.join(name)) {
        Ok(None) => return Ok(None),
        Ok(Some(bytes)) => bytes,
        Err(_) => {
            println!("Kept {name} (linked or unreadable)");
            return Ok(None);
        }
    };
    if !matches_record(record, name, &sha256(&bytes)?) {
        println!("Kept {name} (changed)");
        return Ok(None);
    }
    Ok(Some(Change {
        name: name.into(),
        before: Some(bytes),
        after: None,
    }))
}

fn prepare(
    home: &Path,
    old: Option<Vec<u8>>,
    record: &Value,
    wanted: files::Files,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut next = record.clone();
    let map = next.as_object_mut().ok_or(CONFLICT)?;
    map.remove("previous");
    map.insert("files".into(), json!({}));
    let mut previous = json!({});
    for name in paths().filter(|p| !wanted.contains_key(*p)) {
        if let Some(change) = cleanup_file(home, record, name)? {
            previous[name] = json!(sha256(change.before.as_deref().ok_or(IO)?)?);
            changes.push(change);
        }
    }
    let mut marker = None;
    for (name, data) in wanted {
        check_dirs(home, &name)?;
        let before = read(&home.join(&name))?;
        let hash = sha256(&data)?;
        if let Some(bytes) = &before {
            let digest = if *bytes == data {
                hash.clone()
            } else {
                sha256(bytes)?
            };
            let adopt = !name.starts_with("private-room/") && *bytes == data;
            if !adopt && !matches_record(record, &name, &digest) {
                eprintln!("Conflict in {name}");
                return Err(CONFLICT);
            }
            if digest != hash {
                previous[&name] = json!(digest);
            }
        }
        next["files"][&name] = json!(hash);
        if name == MARKER {
            marker = Some((before, data));
        } else {
            change(&mut changes, &name, before, Some(data));
        }
    }
    let before = read(&home.join("keys.json"))?;
    // An interrupted install can own a section it hasn't written yet.
    let pending_keys = record["previous"].is_object() && record.get("addedKeys").is_some();
    let op = if old.is_none() || pending_keys {
        KeyChange::Install
    } else {
        KeyChange::Upgrade
    };
    let after = keys(before.as_deref(), &mut next, op)?;
    change(&mut changes, "keys.json", before, after);
    let (prior, active) = marker.ok_or(IO)?;
    let complete = Some(files::bytes(&next)?);
    if changes.is_empty() && complete == old && prior.as_ref() == Some(&active) {
        return Ok(changes);
    }
    // An interrupted install can contain any prefix of the writes below.
    // Keep both legitimate hashes for each changed path until all writes
    // finish. Activation is always last. Uninstall can use either receipt.
    next["previous"] = previous;
    let pending = Some(files::bytes(&next)?);
    let mut plan = Vec::new();
    change(&mut plan, MARKER, prior, None);
    change(&mut plan, RECORD, old, pending.clone());
    plan.extend(changes);
    change(&mut plan, RECORD, pending, complete);
    change(&mut plan, MARKER, None, Some(active));
    Ok(plan)
}

pub(super) fn apply(home: &Path, options: &Options) -> Result<()> {
    check_dirs(home, RECORD)?;
    let old = read(&home.join(RECORD))?;
    let record: Value = match &old {
        Some(data) => serde_json::from_slice(data).map_err(|_| CONFLICT)?,
        None if options.remove => return Err("Cerebro has no installation record here."),
        None => json!({"home":home,"files":{}}),
    };
    if record["home"] != json!(home) || !record["files"].is_object() {
        return Err(CONFLICT);
    }
    if options.remove {
        return remove::uninstall(home, options, &record, old.ok_or(IO)?);
    }
    let mut wanted = files::content().map_err(|_| "Could not prepare the bundled Herdr layout.")?;
    let exe = env::current_exe().map_err(|_| "Could not locate the Cerebro executable.")?;
    let open = exe.with_file_name(cerebro_core::package_entry());
    super::package(&open)?;
    wanted.insert(super::LAUNCHER.into(), files::bytes(&json!(open))?);
    let helper = fs::read(exe).map_err(|_| "Could not read the Cerebro executable.")?;
    wanted.insert(HELPER.into(), helper);
    wanted.insert(
        MARKER.into(),
        files::bytes(&json!({"version":VERSION,"home":home}))?,
    );
    let changes = prepare(home, old, &record, wanted)?;
    println!(
        "{} file changes{}",
        changes.len(),
        if options.dry { " (dry run)" } else { "" }
    );
    if options.dry {
        for change in &changes {
            let what = match (&change.before, &change.after) {
                (None, _) => "Add",
                (_, None) => "Remove",
                _ => "Update",
            };
            println!("{what} {}", change.name);
        }
    } else if !changes.is_empty() {
        if options.backup {
            backup(home, &changes)?;
        }
        commit(home, &changes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
