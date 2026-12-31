// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use std::path::PathBuf;

const VIEW: &str = "mods/cerebro-tabs/main.js";
const RETIRED: &str = "mods/cerebro-views/main.js";
const PERSONAL: &str = "private-room/local.binding";

struct Profile(PathBuf);
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn profile() -> Result<Profile> {
    let p = Profile(env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
    ensure(&p.0.join("private-room"))?;
    write(&p.0.join(PERSONAL), b"keep", 0o600)?;
    Ok(p)
}

fn plan(home: &Path, upgrade: bool) -> Result<Vec<Change>> {
    let old = read(&home.join(RECORD))?;
    let record = match &old {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| IO)?,
        None => json!({"home":home,"files":{}}),
    };
    let mut wanted = files::Files::new();
    let version = if upgrade { b"new" } else { b"old" };
    for name in [VIEW, super::super::LAUNCHER, HELPER, MARKER] {
        wanted.insert(name.into(), version.to_vec());
    }
    if !upgrade {
        wanted.insert(RETIRED.into(), b"previous".to_vec());
    }
    prepare(home, old, &record, wanted)
}

fn remove(home: &Path) -> Result<()> {
    apply(
        home,
        &Options {
            remove: true,
            ..Default::default()
        },
    )?;
    for name in [
        RECORD,
        MARKER,
        HELPER,
        super::super::LAUNCHER,
        VIEW,
        "keys.json",
    ] {
        assert!(!home.join(name).exists(), "{name}");
    }
    assert_eq!(
        read(&home.join(PERSONAL))?.as_deref(),
        Some(b"keep".as_slice())
    );
    Ok(())
}

#[test]
fn every_install_and_upgrade_prefix_can_resume_or_uninstall() -> Result<()> {
    for upgrade in [false, true] {
        for resume in [false, true] {
            for count in 1.. {
                let p = profile()?;
                let home = &p.0;
                if upgrade {
                    commit(home, &plan(home, false)?)?;
                }
                let steps = plan(home, upgrade)?;
                if count > steps.len() {
                    break;
                }
                assert_eq!(steps.last().ok_or(IO)?.name, MARKER);
                commit(home, &steps[..count])?;
                assert_eq!(home.join(MARKER).exists(), count == steps.len());
                if resume {
                    commit(home, &plan(home, upgrade)?)?;
                    assert!(plan(home, upgrade)?.is_empty());
                    assert_eq!(home.join(RETIRED).exists(), !upgrade);
                    assert_eq!(
                        read(&home.join(HELPER))?.ok_or(IO)?,
                        if upgrade { b"new" } else { b"old" }
                    );
                }
                remove(home)?;
                assert!(!home.join(RETIRED).exists());
            }
        }
    }
    Ok(())
}

#[test]
fn removed_shortcuts_stay_removed_through_interruption_and_reinstall() -> Result<()> {
    for delete_file in [false, true] {
        let p = profile()?;
        let home = &p.0;
        commit(home, &plan(home, false)?)?;
        let path = home.join("keys.json");
        if delete_file {
            fs::remove_file(&path).map_err(|_| IO)?;
        } else {
            write(&path, br#"{ "global": { "ctrl-f": "my.search" } }"#, 0o600)?;
        }
        let personal = read(&path)?;
        let steps = plan(home, true)?;
        let pending = steps
            .iter()
            .position(|step| step.name == RECORD)
            .ok_or(IO)?;
        commit(home, &steps[..=pending])?;
        for upgrade in [true, false, true] {
            commit(home, &plan(home, upgrade)?)?;
            let record: Value = crate::read_json(&home.join(RECORD))?;
            assert!(record.get("addedKeys").is_none() && record.get("createdKeys").is_none());
            assert_eq!(read(&path)?, personal);
            assert!(plan(home, upgrade)?.is_empty());
        }
        apply(
            home,
            &Options {
                remove: true,
                ..Default::default()
            },
        )?;
        assert_eq!(read(&path)?, personal);
    }
    Ok(())
}

#[test]
fn only_known_unmodified_views_can_be_retired() -> Result<()> {
    let p = profile()?;
    let home = &p.0;
    commit(home, &plan(home, false)?)?;
    let mut record: Value = crate::read_json(&home.join(RECORD))?;
    record["files"][PERSONAL] = json!(sha256(b"keep")?);
    write(&home.join(RECORD), &files::bytes(&record)?, 0o600)?;
    write(&home.join(RETIRED), b"custom", 0o600)?;
    commit(home, &plan(home, true)?)?;
    let next: Value = crate::read_json(&home.join(RECORD))?;
    for name in [PERSONAL, RETIRED] {
        assert!(!owned(&next, name));
    }
    remove(home)?;
    assert_eq!(read(&home.join(RETIRED))?.ok_or(IO)?, b"custom");
    Ok(())
}

#[test]
fn catalog_includes_every_exported_view() -> Result<()> {
    let names = paths().collect::<std::collections::BTreeSet<_>>();
    for name in files::content()?.keys() {
        assert!(names.contains(name.as_str()), "{name}");
    }
    Ok(())
}

#[test]
fn revoke_preserves_replaced_helper_and_broken_shortcuts() -> Result<()> {
    let p = profile()?;
    let home = &p.0;
    commit(home, &plan(home, false)?)?;
    write(&home.join(HELPER), b"local", 0o700)?;
    write(&home.join("keys.json"), b"{", 0o600)?;
    apply(
        home,
        &Options {
            remove: true,
            backup: true,
            ..Default::default()
        },
    )?;
    let dir = fs::read_dir(home)
        .map_err(|_| IO)?
        .flatten()
        .find(|d| {
            d.file_name()
                .to_string_lossy()
                .starts_with("cerebro-backup-")
        })
        .ok_or(IO)?
        .path();
    assert!(!home.join(MARKER).exists());
    assert!(!home.join(HELPER).exists());
    assert_eq!(read(&dir.join(HELPER))?.ok_or(IO)?, b"local");
    assert_eq!(read(&home.join("keys.json"))?.ok_or(IO)?, b"{");
    Ok(())
}

#[test]
fn changed_file_during_upgrade_preserves_the_edit_and_rolls_back() -> Result<()> {
    let p = profile()?;
    let home = &p.0;
    commit(home, &plan(home, false)?)?;
    let steps = plan(home, true)?;
    let old = read(&home.join(RECORD))?;
    write(&home.join(VIEW), b"personal", 0o600)?;
    assert_eq!(commit(home, &steps), Err(CONFLICT));
    assert_eq!(read(&home.join(RECORD))?, old);
    assert_eq!(read(&home.join(MARKER))?.ok_or(IO)?, b"old");
    assert_eq!(read(&home.join(RETIRED))?.ok_or(IO)?, b"previous");
    assert_eq!(read(&home.join(VIEW))?.ok_or(IO)?, b"personal");
    Ok(())
}
