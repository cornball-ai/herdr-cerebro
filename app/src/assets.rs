// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Disabled features keep the list of owned paths, without embedding their payloads.
#[cfg(unix)]
use cerebro_core::{IO, Result, ensure, process::sha256, save, write};
#[cfg(unix)]
use std::collections::BTreeMap;
#[cfg(unix)]
use std::{fs, path::Path};

pub const UNSAFE: &str = "Cerebro found an unexpected link or reader in this profile.";
#[cfg(unix)]
const CONFLICT: &str = "A local Cerebro mod has edits. Left it unchanged.";

#[cfg(feature = "agent-chat")]
const VIEW_MANIFEST: &[u8] = include_bytes!("../mods/cerebro-views/mod.json");
#[cfg(not(feature = "agent-chat"))]
const VIEW_MANIFEST: &[u8] = br#"{"place":"none"}"#;

macro_rules! asset {
    ($feature:literal, $path:literal) => {{
        #[cfg(feature = $feature)]
        {
            Some(include_bytes!(concat!("../", $path)))
        }
        #[cfg(not(feature = $feature))]
        {
            None
        }
    }};
}

#[cfg(unix)]
const HELPERS: &[(&str, bool)] = &[
    ("cerebro-agent/reader", cfg!(feature = "agent-chat")),
    ("replide/helper", cfg!(feature = "replide")),
];
#[cfg(unix)]
const TARGET: &str = "../../private-room/helper";

type File = (&'static str, Option<&'static [u8]>);
// The managed installer and the Gallery exporter share one embedded inventory.
static MODS: &[(&str, &[File])] = &[
    (
        "cerebro-matrix",
        &[
            ("desktop.js", asset!("matrix", "shared/desktop.js")),
            (
                "HERDR-LICENSE",
                asset!("matrix", "standalone/HERDR-LICENSE"),
            ),
            ("emoji.js", asset!("matrix", "shared/emoji.js")),
            ("glyphs.js", asset!("matrix", "assets/glyphs.js")),
            ("main.js", asset!("matrix", "mods/cerebro-matrix/main.js")),
            ("mod.json", asset!("matrix", "mods/cerebro-matrix/mod.json")),
            (
                "settings.js",
                asset!("matrix", "mods/cerebro-matrix/settings.js"),
            ),
        ],
    ),
    (
        "cerebro-direct",
        &[
            ("avatar.js", asset!("matrix", "shared/avatar.js")),
            ("composer.js", asset!("matrix", "shared/composer.js")),
            ("desktop.js", asset!("matrix", "shared/desktop.js")),
            (
                "conversation.js",
                asset!("matrix", "shared/conversation.js"),
            ),
            (
                "create.js",
                asset!("matrix", "mods/cerebro-direct/create.js"),
            ),
            ("emoji.js", asset!("matrix", "shared/emoji.js")),
            ("glyphs.js", asset!("matrix", "assets/glyphs.js")),
            ("main.js", asset!("matrix", "mods/cerebro-direct/main.js")),
            ("media.js", asset!("matrix", "mods/cerebro-direct/media.js")),
            ("pane.js", asset!("matrix", "mods/cerebro-direct/pane.js")),
            (
                "timeline.js",
                asset!("matrix", "mods/cerebro-direct/timeline.js"),
            ),
            ("audio-play.svg", asset!("matrix", "assets/audio-play.svg")),
            ("audio-save.svg", asset!("matrix", "assets/audio-save.svg")),
            ("mod.json", asset!("matrix", "mods/cerebro-direct/mod.json")),
            ("names.js", asset!("matrix", "assets/names.js")),
            ("room.js", asset!("matrix", "mods/cerebro-direct/room.js")),
            (
                "member.js",
                asset!("matrix", "mods/cerebro-direct/member.js"),
            ),
            ("shortcodes.js", asset!("matrix", "shared/shortcodes.js")),
        ],
    ),
    (
        "cerebro-views",
        &[
            ("desktop.js", Some(include_bytes!("../shared/desktop.js"))),
            (
                "EMOJI-NAMES-NOTICE",
                Some(include_bytes!("../assets/EMOJI-NAMES-NOTICE")),
            ),
            (
                "EMOJI-NOTICE",
                Some(include_bytes!("../assets/EMOJI-NOTICE")),
            ),
            (
                "HERDR-LICENSE",
                Some(include_bytes!("../standalone/HERDR-LICENSE")),
            ),
            ("SERVER-ICONS", asset!("matrix", "assets/NOTICE")),
            (
                "LicenseRef-Cornball-Logo.txt",
                asset!("matrix", "../LICENSES/LicenseRef-Cornball-Logo.txt"),
            ),
            (
                "agents.js",
                Some(include_bytes!("../mods/cerebro-views/agents.js")),
            ),
            ("attach.svg", Some(include_bytes!("../assets/attach.svg"))),
            ("avatar.js", Some(include_bytes!("../shared/avatar.js"))),
            ("call.svg", asset!("matrix", "assets/call.svg")),
            ("camera.svg", asset!("matrix", "assets/camera.svg")),
            ("dismiss.svg", Some(include_bytes!("../assets/dismiss.svg"))),
            ("emoji-0.png", Some(include_bytes!("../assets/emoji-0.png"))),
            ("emoji-1.png", Some(include_bytes!("../assets/emoji-1.png"))),
            ("emoji-2.png", Some(include_bytes!("../assets/emoji-2.png"))),
            ("emoji-3.png", Some(include_bytes!("../assets/emoji-3.png"))),
            (
                "main.js",
                Some(include_bytes!("../mods/cerebro-views/main.js")),
            ),
            (
                "matrix-icon.svg",
                asset!("matrix", "assets/matrix-icon.svg"),
            ),
            ("mic.svg", Some(include_bytes!("../assets/mic.svg"))),
            ("mod.json", Some(VIEW_MANIFEST)),
            ("modes.js", Some(include_bytes!("../shared/modes.js"))),
            (
                "panel.js",
                Some(include_bytes!("../mods/cerebro-views/panel.js")),
            ),
            (
                "recent.js",
                Some(include_bytes!("../mods/cerebro-views/recent.js")),
            ),
            // Official packages supply this beside the executable.
            ("server_cornball.png", None),
            ("smile.svg", Some(include_bytes!("../assets/smile.svg"))),
            (
                "stop-recording.svg",
                Some(include_bytes!("../assets/stop-recording.svg")),
            ),
            ("title.js", Some(include_bytes!("../shared/title.js"))),
        ],
    ),
    (
        "cerebro-agent",
        &[
            ("composer.js", asset!("agent-chat", "shared/composer.js")),
            ("desktop.js", asset!("agent-chat", "shared/desktop.js")),
            (
                "conversation.js",
                asset!("agent-chat", "shared/conversation.js"),
            ),
            ("emoji.js", asset!("agent-chat", "shared/emoji.js")),
            ("glyphs.js", asset!("agent-chat", "assets/glyphs.js")),
            (
                "history.js",
                asset!("agent-chat", "mods/cerebro-agent/history.js"),
            ),
            (
                "main.js",
                asset!("agent-chat", "mods/cerebro-agent/main.js"),
            ),
            (
                "mod.json",
                asset!("agent-chat", "mods/cerebro-agent/mod.json"),
            ),
            ("modes.js", asset!("agent-chat", "shared/modes.js")),
            ("names.js", asset!("agent-chat", "assets/names.js")),
            (
                "pending.js",
                asset!("agent-chat", "mods/cerebro-agent/pending.js"),
            ),
            (
                "shortcodes.js",
                asset!("agent-chat", "shared/shortcodes.js"),
            ),
        ],
    ),
    // Retire the previous Script files. Personal edits stop the upgrade.
    (
        "cerebro-script",
        &[
            ("files.js", None),
            ("document.js", None),
            ("main.js", None),
            ("mod.json", None),
            ("lines.js", None),
            ("modes.js", None),
        ],
    ),
    (
        "replide",
        &[
            ("console.js", asset!("replide", "mods/replide/console.js")),
            ("document.js", asset!("replide", "mods/replide/document.js")),
            ("files.js", asset!("replide", "mods/replide/files.js")),
            ("lines.js", asset!("replide", "mods/replide/lines.js")),
            ("main.js", asset!("replide", "mods/replide/main.js")),
            ("mod.json", asset!("replide", "mods/replide/mod.json")),
        ],
    ),
    (
        "cerebro-tabs",
        &[
            (
                "HERDR-LICENSE",
                Some(include_bytes!("../standalone/HERDR-LICENSE")),
            ),
            ("cerebro.png", Some(include_bytes!("../assets/cerebro.png"))),
            (
                "main.js",
                Some(include_bytes!("../mods/cerebro-tabs/main.js")),
            ),
            (
                "mod.json",
                Some(include_bytes!("../mods/cerebro-tabs/mod.json")),
            ),
            (
                "sidebar.js",
                Some(include_bytes!("../mods/cerebro-tabs/sidebar.js")),
            ),
            ("title.js", Some(include_bytes!("../shared/title.js"))),
        ],
    ),
];

#[cfg(unix)]
fn contents(path: &Path) -> Result<Option<Vec<u8>>> {
    if path.is_symlink() {
        return Err(UNSAFE);
    }
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(IO),
    }
}

#[cfg(unix)]
fn package_logo(exe: &Path) -> Result<Option<Vec<u8>>> {
    if !cfg!(feature = "matrix") {
        return Ok(None);
    }
    let path = exe.with_file_name("server_cornball.png");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() == 64_688 => {}
        _ => return Err("Unexpected Cornball logo. Move server_cornball.png out of the package."),
    }
    let bytes = fs::read(path).map_err(|_| IO)?;
    if sha256(&bytes)? != "4640ff0a8d2e76ed84dfb71dc8436227ef41202e83f0ee592740094d7c4a08aa" {
        return Err("The Cornball logo changed. Move server_cornball.png out of the package.");
    }
    Ok(Some(bytes))
}

fn asset_for<'a>(
    name: &str,
    (file, data): File,
    paused: bool,
    logo: Option<&'a [u8]>,
) -> Option<&'a [u8]> {
    if name == "cerebro-views" {
        match file {
            "server_cornball.png" => return logo,
            "LicenseRef-Cornball-Logo.txt" if logo.is_none() => return None,
            _ => {}
        }
    }
    if paused && name == "cerebro-direct" {
        match file {
            "main.js" => Some(include_bytes!("../mods/cerebro-direct/disabled.js")),
            "mod.json" => Some(br#"{"place":"none"}"#),
            _ => None,
        }
    } else {
        data
    }
}

#[cfg(all(feature = "matrix", feature = "agent-chat", not(feature = "replide")))]
pub fn gallery_files() -> impl Iterator<Item = (&'static str, &'static str, &'static [u8])> {
    MODS.iter().flat_map(|&(name, files)| {
        files.iter().filter_map(move |&entry| {
            asset_for(name, entry, false, None).map(|data| (name, entry.0, data))
        })
    })
}

#[cfg(unix)]
fn recognized(
    installed: &BTreeMap<String, String>,
    earlier: &BTreeMap<String, String>,
    key: &str,
    digest: &str,
) -> bool {
    installed.get(key).is_some_and(|s| s == digest) || earlier.get(key).is_some_and(|s| s == digest)
}

// Validate every path even if a different part of the profile has edits.
#[cfg(unix)]
pub fn check_links(home: &Path, private: &Path) -> Result<()> {
    let mods = home.join("mods");
    if mods.is_symlink()
        || private.is_symlink()
        || private.join("helper").is_symlink()
        || private.join("installed.json").is_symlink()
    {
        return Err(UNSAFE);
    }
    for &(name, files) in MODS {
        let dir = mods.join(name);
        if dir.is_symlink() || files.iter().any(|(file, _)| dir.join(file).is_symlink()) {
            return Err(UNSAFE);
        }
    }
    for &(path, _) in HELPERS {
        let reader = mods.join(path);
        if reader.is_symlink() {
            if fs::read_link(&reader).map_err(|_| IO)? != Path::new(TARGET) {
                return Err(UNSAFE);
            }
        } else if reader.try_exists().map_err(|_| IO)? {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

#[cfg(unix)]
pub fn install(home: &Path, private: &Path, exe: &Path) -> Result<()> {
    let mods = home.join("mods");
    let logo = package_logo(exe)?;
    let state = private.join("installed.json");
    let paused = !cfg!(feature = "matrix")
        && fs::read_dir(private).map_err(|_| IO)?.flatten().any(|e| {
            e.file_name() == "space.json" || e.path().extension().is_some_and(|s| s == "space")
        });
    // Only the fixed table above supplies paths. A profile predating the
    // inventory can switch directly from the last combined package.
    let record = contents(&state)?;
    let installed: BTreeMap<String, String> = serde_json::from_slice(
        record
            .as_deref()
            .unwrap_or(include_bytes!("../dev25/mods.json")),
    )
    .map_err(|_| IO)?;
    let earlier = if record.is_none() {
        serde_json::from_slice(include_bytes!("../dev25/earlier.json")).map_err(|_| IO)?
    } else {
        BTreeMap::new()
    };
    let mut changes = Vec::new();
    let mut next = BTreeMap::new();
    for &(name, files) in MODS {
        let dir = mods.join(name);
        if dir.is_symlink() {
            return Err(UNSAFE);
        }
        for &(file, original) in files {
            let wanted = asset_for(name, (file, original), paused, logo.as_deref());
            if let Some(data) = wanted {
                next.insert(format!("{name}/{file}"), sha256(data)?);
            }
            let path = dir.join(file);
            let current = contents(&path)?;
            if current.as_deref() == wanted {
                continue;
            }
            if let Some(bytes) = current
                && !recognized(
                    &installed,
                    &earlier,
                    &format!("{name}/{file}"),
                    &sha256(&bytes)?,
                )
            {
                eprintln!("Edited file {}", path.display());
                return Err(CONFLICT);
            }
            changes.push((path, wanted));
        }
    }
    let helper = private.join("helper");
    let bytes = fs::read(exe).map_err(|_| IO)?;
    if contents(&helper)?.as_ref() != Some(&bytes) {
        write(&helper, &bytes, 0o700)?;
    }
    for (path, desired) in changes {
        if let Some(data) = desired {
            ensure(path.parent().ok_or(IO)?)?;
            write(&path, data, 0o600)?;
        } else {
            fs::remove_file(path).map_err(|_| IO)?;
        }
    }
    // An interrupted upgrade can leave current files with yesterday's hashes.
    if record.is_none() || next != installed {
        save(&state, &next)?;
    }
    for &(path, enabled) in HELPERS {
        let reader = mods.join(path);
        if enabled {
            if !reader.is_symlink() {
                std::os::unix::fs::symlink(TARGET, reader).map_err(|_| IO)?;
            }
        } else if reader.is_symlink() {
            fs::remove_file(reader).map_err(|_| IO)?;
        }
    }
    for &(name, files) in MODS {
        if files.iter().all(|(_, data)| data.is_none()) {
            // Nonempty directories may hold personal files. Leave them alone.
            let _ = fs::remove_dir(mods.join(name));
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(feature = "matrix")]
    #[test]
    fn package_logo_rejects_edits_and_links() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        ensure(&dir)?;
        let exe = dir.join("cerebro");
        let logo = dir.join("server_cornball.png");
        assert!(package_logo(&exe)?.is_none());
        write(&logo, b"short", 0o600)?;
        assert!(package_logo(&exe).is_err());
        write(&logo, &vec![0; 64_688], 0o600)?;
        assert!(package_logo(&exe).is_err());
        fs::remove_file(&logo).map_err(|_| IO)?;
        std::os::unix::fs::symlink("missing", &logo).map_err(|_| IO)?;
        assert!(package_logo(&exe).is_err());
        fs::remove_dir_all(dir).map_err(|_| IO)
    }

    #[test]
    fn inventory_covers_the_previous_package_and_only_known_edits() -> Result<()> {
        let stock: BTreeMap<String, String> =
            serde_json::from_slice(include_bytes!("../dev25/mods.json")).map_err(|_| IO)?;
        let old: BTreeMap<String, String> =
            serde_json::from_slice(include_bytes!("../dev25/earlier.json")).map_err(|_| IO)?;
        // Keep the dev25 checksums historical. Later additions have no
        // trusted predecessor when upgrading a profile without an inventory.
        let mut expected: std::collections::BTreeSet<_> = stock.keys().cloned().collect();
        assert!(expected.insert("cerebro-views/LicenseRef-Cornball-Logo.txt".to_owned()));
        assert!(expected.insert("cerebro-direct/create.js".to_owned()));
        assert!(expected.insert("cerebro-direct/member.js".to_owned()));
        assert!(expected.insert("cerebro-direct/pane.js".to_owned()));
        assert!(expected.insert("cerebro-direct/timeline.js".to_owned()));
        assert!(expected.insert("cerebro-matrix/emoji.js".to_owned()));
        assert!(expected.insert("cerebro-matrix/glyphs.js".to_owned()));
        assert!(expected.insert("cerebro-direct/audio-play.svg".to_owned()));
        assert!(expected.insert("cerebro-views/camera.svg".to_owned()));
        assert!(expected.insert("cerebro-direct/audio-save.svg".to_owned()));
        for name in ["agent", "direct", "matrix", "views"] {
            assert!(expected.insert(format!("cerebro-{name}/desktop.js")));
        }
        for file in [
            "document.js",
            "files.js",
            "lines.js",
            "main.js",
            "mod.json",
            "modes.js",
        ] {
            assert!(expected.insert(format!("cerebro-script/{file}")));
            let file = if file == "modes.js" {
                "console.js"
            } else {
                file
            };
            assert!(expected.insert(format!("replide/{file}")));
        }
        for &(name, files) in MODS {
            for &(file, _) in files {
                assert!(expected.remove(&format!("{name}/{file}")), "{name}/{file}");
            }
        }
        assert!(expected.is_empty(), "missing assets: {expected:?}");
        let key = "cerebro-direct/main.js";
        assert!(recognized(&stock, &old, key, &old[key]));
        assert!(!recognized(&stock, &BTreeMap::new(), key, &old[key]));
        assert!(!recognized(&stock, &old, key, "local"));
        Ok(())
    }

    #[test]
    fn rerun_repairs_stale_inventory_when_files_already_match() -> Result<()> {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let private = home.join("private-room");
        ensure(&private)?;
        let state = private.join("installed.json");
        let exe = Path::new("/bin/true");
        install(&home, &private, exe)?;
        let correct = fs::read(&state).map_err(|_| IO)?;
        // The last upgrade installed every file, then failed to save its inventory.
        write(&state, br#"{"obsolete":"previous"}"#, 0o600)?;
        install(&home, &private, exe)?;
        let repaired = fs::read(&state).map_err(|_| IO)?;
        fs::remove_dir_all(home).map_err(|_| IO)?;
        assert!(
            correct == repaired,
            "the old inventory survived a clean rerun"
        );
        Ok(())
    }

    #[test]
    fn edited_file_and_link_leave_other_assets_untouched() -> Result<()> {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let private = home.join("private-room");
        let dir = home.join("mods/cerebro-direct");
        ensure(&private)?;
        ensure(&dir)?;
        write(&dir.join("main.js"), b"local", 0o600)?;
        check_links(&home, &private)?;
        assert_eq!(
            install(&home, &private, Path::new("/bin/true")),
            Err(CONFLICT)
        );
        assert!(!private.join("helper").exists());
        std::os::unix::fs::symlink("main.js", dir.join("mod.json")).map_err(|_| IO)?;
        assert_eq!(check_links(&home, &private), Err(UNSAFE));
        fs::remove_dir_all(home).map_err(|_| IO)
    }
}
