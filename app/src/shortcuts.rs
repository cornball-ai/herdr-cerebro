// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{IO, Result, write};
use serde_json::{Value, json};
use std::{fs, path::Path};

const CHORD: &str = "ctrl-shift-space";
const ACTION: &str = "cerebro-views.toggle";
const PREVIOUS: &str = "mod.open:cerebro-agent";
const INVALID: &str = "Could not update keys.json safely. Your shortcuts are unchanged.";

// Insert one member without reformatting a personal key file. Verify the
// resulting document against the intended JSON before touching the profile.
fn amended(source: &str) -> Result<Option<String>> {
    let mut expected: Value = serde_json::from_str(source).map_err(|_| INVALID)?;
    let root = expected.as_object_mut().ok_or(INVALID)?;
    if root.get("global").and_then(|v| v.get(CHORD)) == Some(&json!(PREVIOUS)) {
        root.get_mut("global").ok_or(INVALID)?[CHORD] = json!(ACTION);
        let result = source.replacen(&format!(r#""{PREVIOUS}""#), &format!(r#""{ACTION}""#), 1);
        if serde_json::from_str::<Value>(&result).map_err(|_| INVALID)? != expected {
            return Err(INVALID);
        }
        return Ok(Some(result));
    }
    default_global(source, CHORD, ACTION)
}

fn default_global(source: &str, chord: &str, command: &str) -> Result<Option<String>> {
    let mut expected: Value = serde_json::from_str(source).map_err(|_| INVALID)?;
    let root = expected.as_object_mut().ok_or(INVALID)?;
    if root.values().any(|section| section.get(chord).is_some()) {
        return Ok(None);
    }
    let exists = root.contains_key("global");
    let section = root
        .entry("global")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(INVALID)?;
    section.insert(chord.into(), json!(command));
    let (tail, key) = if exists {
        let (_, rest) = source.split_once("\"global\"").ok_or(INVALID)?;
        (
            rest.trim_start()
                .strip_prefix(':')
                .ok_or(INVALID)?
                .trim_start(),
            format!(r#""{chord}": "{command}""#),
        )
    } else {
        (
            source.trim_start(),
            format!(r#""global": {{ "{chord}": "{command}" }}"#),
        )
    };
    let rest = tail.strip_prefix('{').ok_or(INVALID)?;
    let comma = if rest.trim_start().starts_with('}') {
        ""
    } else {
        ","
    };
    let mut result = source.to_owned();
    result.insert_str(source.len() - rest.len(), &format!("\n    {key}{comma}"));
    if serde_json::from_str::<Value>(&result).map_err(|_| INVALID)? != expected {
        return Err(INVALID);
    }
    Ok(Some(result))
}

// Preserve global navigation in other layouts and any custom key assignments.
pub fn navigation(source: &str) -> Result<Option<String>> {
    const SECTION: &str = "layout:cerebro";
    let mut expected: Value = serde_json::from_str(source).map_err(|_| INVALID)?;
    let mut add = serde_json::Map::new();
    let free =
        |key: &str| expected[SECTION].get(key).is_none() && expected["terminal"].get(key).is_none();
    for key in ["ctrl-n", "ctrl-shift-n"] {
        if expected["global"][key] == "space.new" && free(key) {
            add.insert(key.into(), json!("cerebro-views.new-home"));
        }
    }
    for modifier in ["ctrl", "alt"] {
        for i in 1..=9 {
            let key = format!("{modifier}-{i}");
            if expected["global"][&key] == format!("space.select:{i}") && free(&key) {
                add.insert(key, json!(format!("cerebro-views.space{i}")));
            }
        }
    }
    if add.is_empty() {
        return Ok(None);
    }
    let mut result = source.to_string();
    if let Some(existing) = expected.get_mut(SECTION) {
        let settings = existing.as_object_mut().ok_or(INVALID)?;
        let comma = if settings.is_empty() { "" } else { "," };
        let (_, after) = source.split_once(r#""layout:cerebro""#).ok_or(INVALID)?;
        let rest = after
            .trim_start()
            .strip_prefix(':')
            .ok_or(INVALID)?
            .trim_start()
            .strip_prefix('{')
            .ok_or(INVALID)?;
        let entries = serde_json::to_string(&add).map_err(|_| INVALID)?;
        result.insert_str(
            source.len() - rest.len(),
            &format!("{}{comma}", &entries[1..entries.len() - 1]),
        );
        settings.extend(add);
    } else {
        let rest = source.trim_start().strip_prefix('{').ok_or(INVALID)?;
        let section = serde_json::to_string_pretty(&add)
            .map_err(|_| INVALID)?
            .replace('\n', "\n  ");
        result.insert_str(
            source.len() - rest.len(),
            &format!("\n  \"{SECTION}\": {section},"),
        );
        expected[SECTION] = Value::Object(add);
    }
    if serde_json::from_str::<Value>(&result).map_err(|_| INVALID)? != expected {
        return Err(INVALID);
    }
    Ok(Some(result))
}

const ROOM_SEARCH: &str = "mod.open:cerebro-direct";

fn room_search(source: &str, add: bool) -> Result<Option<String>> {
    let mut keys: Value = serde_json::from_str(source).map_err(|_| INVALID)?;
    if keys["global"]["ctrl-f"] == "app.palette" {
        // Preserve the key file's formatting and other uses of app.palette.
        let (head, tail) = source.split_once("\"ctrl-f\"").ok_or(INVALID)?;
        let next = format!(
            "{head}\"ctrl-f\"{}",
            tail.replacen("\"app.palette\"", &format!("\"{ROOM_SEARCH}\""), 1)
        );
        keys["global"]["ctrl-f"] = ROOM_SEARCH.into();
        if serde_json::from_str::<Value>(&next).map_err(|_| INVALID)? == keys {
            return Ok(Some(next));
        }
        return Ok(None);
    }
    if add {
        default_global(source, "ctrl-f", ROOM_SEARCH)
    } else {
        Ok(None)
    }
}

// Drop one shipped binding and its adjacent comma. Validate the whole
// document so a matching chord in a different section stays untouched.
fn without(source: &str, chord: &str, action: &str, expected: &Value) -> Result<String> {
    let key = format!(r#""{chord}""#);
    let value = format!(r#""{action}""#);
    for (at, _) in source.match_indices(&key) {
        let Some(tail) = source[at + key.len()..]
            .trim_start()
            .strip_prefix(':')
            .and_then(|s| s.trim_start().strip_prefix(&value))
        else {
            continue;
        };
        let before = &source[..at];
        let next = if let Some(prefix) = before.trim_end().strip_suffix(',') {
            format!("{prefix}{tail}")
        } else if let Some(suffix) = tail.trim_start().strip_prefix(',') {
            format!("{before}{}", suffix.trim_start())
        } else {
            format!("{before}{tail}")
        };
        if serde_json::from_str::<Value>(&next).is_ok_and(|v| &v == expected) {
            return Ok(next);
        }
    }
    Err(INVALID)
}

#[cfg_attr(windows, allow(dead_code))] // Only the managed launcher applies global keys.
pub struct Plan {
    original: Option<String>,
    replacement: Option<String>,
    marker: &'static [u8],
}

#[cfg_attr(windows, allow(dead_code))]
impl Plan {
    pub fn apply(self, path: &Path) -> Result<()> {
        if let Some(next) = self.replacement {
            if path.try_exists().map_err(|_| IO)? != self.original.is_some()
                || self
                    .original
                    .is_some_and(|old| fs::read_to_string(path).ok() != Some(old))
            {
                return Err(INVALID);
            }
            write(path, next.as_bytes(), 0o600)?;
        }
        write(
            &path.with_file_name(".cerebro-search-default"),
            self.marker,
            0o600,
        )
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub fn prepare(path: &Path, seed: &Path) -> Result<Option<Plan>> {
    let missing = !path.try_exists().map_err(|_| IO)?;
    if path.is_symlink() {
        return Err(INVALID);
    }
    let text = fs::read_to_string(if missing { seed } else { path }).map_err(|_| IO)?;
    // Default bindings are a one-time migration. A removed shortcut is an
    // explicit choice, including when it returns a key to the terminal.
    let marker = path.with_file_name(".cerebro-search-default");
    let migrated = marker.try_exists().map_err(|_| IO)?;
    let version = fs::read(&marker).unwrap_or_default();
    let matrix = cfg!(feature = "matrix");
    let agent = cfg!(feature = "agent-chat");
    let was_matrix = version == b"3\n" || version.starts_with(b"matrix");
    let was_agent = version == b"3\n" || version.starts_with(b"agent-chat");
    let was_editor_only = version.starts_with(b"replide");
    if !missing
        && (was_matrix || was_agent || was_editor_only)
        && was_matrix == matrix
        && was_agent == agent
    {
        return Ok(None);
    }
    let mut keys: Value = serde_json::from_str(&text).map_err(|_| INVALID)?;
    // Only restore a binding we actually removed when disabling its feature.
    // Preserve the user's choice to leave a chord unbound.
    let no_search = !missing
        && if was_matrix {
            keys["global"]["ctrl-f"] != ROOM_SEARCH
        } else {
            version == b"2\n"
                || version.ends_with(b"-no-search\n")
                || version == b"replide-no-both\n"
        };
    let no_toggle = !missing
        && if was_agent {
            keys["global"][CHORD] != ACTION
        } else {
            version.ends_with(b"-no-toggle\n") || version == b"replide-no-both\n"
        };
    let current: &'static [u8] = if matrix && agent {
        b"3\n"
    } else if !matrix && !agent {
        match (no_search, no_toggle) {
            (true, true) => b"replide-no-both\n",
            (true, false) => b"replide-no-search\n",
            (false, true) => b"replide-no-toggle\n",
            (false, false) => b"replide\n",
        }
    } else if matrix {
        if no_toggle {
            b"matrix-no-toggle\n"
        } else {
            b"matrix\n"
        }
    } else if no_search {
        b"agent-chat-no-search\n"
    } else {
        b"agent-chat\n"
    };
    let mut source = text.clone();
    for (enabled, chord, action) in [
        (cfg!(feature = "agent-chat"), CHORD, ACTION),
        (cfg!(feature = "matrix"), "ctrl-f", ROOM_SEARCH),
    ] {
        if !enabled && keys["global"][chord] == action {
            keys["global"].as_object_mut().ok_or(INVALID)?.remove(chord);
            source = without(&source, chord, action, &keys)?;
        }
    }
    let amended = if agent && (missing || (!was_agent && !no_toggle)) {
        amended(&source)?
    } else {
        None
    };
    // Navigation is shared. Switching features never resets its shortcuts.
    let nav = if missing || (!was_matrix && !was_agent && !was_editor_only) {
        navigation(amended.as_deref().unwrap_or(&source))?
    } else {
        None
    };
    let find = if matrix && (missing || (!was_matrix && version != b"2\n" && !no_search)) {
        room_search(
            nav.as_ref().or(amended.as_ref()).unwrap_or(&source),
            missing || !migrated || version == b"agent-chat\n" || was_editor_only,
        )?
    } else {
        None
    };
    let result = find.or(nav).or(amended).unwrap_or(source);
    Ok(Some(Plan {
        replacement: (missing || result != text).then_some(result),
        original: (!missing).then_some(text),
        marker: current,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn install(path: &Path, seed: &Path) -> Result<()> {
        if let Some(plan) = prepare(path, seed)? {
            plan.apply(path)?;
        }
        Ok(())
    }
    #[test]
    fn disable_keeps_order_spacing_and_other_sections() -> Result<()> {
        let before = r#"{ "other":{"ctrl-f":"app.palette"}, "global":{
  "z": "last",
  "ctrl-f" : "app.palette",
  "a":"first" } }
"#;
        let after = before.replace("  \"ctrl-f\" : \"app.palette\",\n", "");
        let expected = serde_json::from_str(&after).map_err(|_| INVALID)?;
        assert_eq!(without(before, "ctrl-f", "app.palette", &expected)?, after);
        Ok(())
    }
    #[test]
    fn remap_only_default_numbers_in_cerebro() -> Result<()> {
        for extra in [json!({}), json!({"alt-2":"custom"})] {
            let mut root = json!({"global":{"ctrl-1":"space.select:1","alt-2":"space.select:2",
                "ctrl-3":"user.command"},"layout:main":{"ctrl-1":"old"}});
            if extra.get("alt-2").is_some() {
                root["layout:cerebro"] = extra;
            }
            let edited = navigation(&root.to_string())?.ok_or(INVALID)?;
            let data: Value = serde_json::from_str(&edited).map_err(|_| INVALID)?;
            assert_eq!(data["global"], root["global"]);
            assert_eq!(data["layout:main"], root["layout:main"]);
            let view = &data["layout:cerebro"];
            assert_eq!(view["ctrl-1"], "cerebro-views.space1");
            assert!(view.get("ctrl-3").is_none());
            assert_eq!(
                view["alt-2"],
                if root.get("layout:cerebro").is_some() {
                    "custom"
                } else {
                    "cerebro-views.space2"
                }
            );
            assert!(navigation(&edited)?.is_none());
        }
        Ok(())
    }
    #[test]
    fn new_space_starts_at_home_only_in_cerebro() -> Result<()> {
        let source =
            json!({"global":{"ctrl-n":"space.new","ctrl-t":"tab.new","ctrl-shift-n":"space.new"}});
        let edited = navigation(&source.to_string())?.ok_or(INVALID)?;
        let next: Value = serde_json::from_str(&edited).map_err(|_| INVALID)?;
        assert_eq!(next["global"], source["global"]);
        assert_eq!(
            next["layout:cerebro"],
            json!({"ctrl-n":"cerebro-views.new-home", "ctrl-shift-n":"cerebro-views.new-home"})
        );
        assert!(navigation(&edited)?.is_none());
        for custom in [
            json!({"global":{"ctrl-n":"my-action"}}),
            json!({"global":{"ctrl-shift-n":"space.new"},"terminal":{"ctrl-shift-n":"mine"}}),
            json!({"global":{"ctrl-n":"space.new"},"layout:cerebro":{"ctrl-n":"my-action"}}),
        ] {
            assert!(navigation(&custom.to_string())?.is_none());
        }
        Ok(())
    }
    #[test]
    fn adds_once_and_keeps_existing_bytes() -> Result<()> {
        for source in [
            "{}",
            r#"{"global":{}}"#,
            r#"{"terminal": {"ctrl-d": "terminal"}}"#,
            r#"{"global" : {"ctrl-a": "terminal"}, "layout:main": {}}"#,
        ] {
            let next = amended(source)?.ok_or(INVALID)?;
            let data: Value = serde_json::from_str(&next).map_err(|_| INVALID)?;
            assert_eq!(data["global"][CHORD], ACTION);
            assert!(amended(&next)?.is_none());
            if source.contains("ctrl-a") {
                assert!(next.contains(r#""ctrl-a": "terminal""#));
            }
        }
        Ok(())
    }
    #[test]
    fn upgrades_keep_overrides_and_shortcuts_can_be_removed() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).map_err(|_| IO)?;
        let file = root.join("keys.json");
        write(&root.join(".cerebro-search-default"), b"2\n", 0o600)?;
        let keys = json!({"global":{"ctrl-shift-n":"space.new","ctrl-f":"app.palette"}});
        write(&file, keys.to_string().as_bytes(), 0o600)?;
        install(&file, &file)?;
        let next: Value = crate::read_json(&file)?;
        assert_eq!(next["global"]["ctrl-f"], "app.palette");
        assert_eq!(
            next["global"][CHORD] == ACTION,
            cfg!(feature = "agent-chat")
        );
        assert_eq!(
            next["layout:cerebro"]["ctrl-shift-n"],
            "cerebro-views.new-home"
        );
        write(&file, keys.to_string().as_bytes(), 0o600)?;
        install(&file, &file)?;
        assert_eq!(crate::read_json::<Value>(&file)?, keys);
        fs::remove_dir_all(&root).map_err(|_| IO)
    }
    #[test]
    #[cfg(feature = "matrix")]
    fn deleting_search_binding_restores_terminal_ctrl_f() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).map_err(|_| IO)?;
        let seed = root.join("seed");
        let file = root.join("keys.json");
        write(&seed, b"{}", 0o600)?;
        install(&file, &seed)?;
        let mut keys: Value = crate::read_json(&file)?;
        assert_eq!(keys["global"]["ctrl-f"], ROOM_SEARCH);
        keys["global"]
            .as_object_mut()
            .ok_or(INVALID)?
            .remove("ctrl-f");
        write(&file, keys.to_string().as_bytes(), 0o600)?;
        install(&file, &seed)?;
        assert_eq!(crate::read_json::<Value>(&file)?, keys);
        fs::remove_dir_all(&root).map_err(|_| IO)
    }
    #[test]
    fn search_default_respects_overrides() -> Result<()> {
        let add = |s: &str| room_search(s, true);
        let old = r#"{"global":{"ctrl-shift-p":"app.palette","ctrl-f":"app.palette"}}"#;
        let next: Value =
            serde_json::from_str(&room_search(old, false)?.ok_or(INVALID)?).map_err(|_| INVALID)?;
        assert_eq!(next["global"]["ctrl-f"], ROOM_SEARCH);
        assert_eq!(next["global"]["ctrl-shift-p"], "app.palette");
        assert_eq!(room_search(r#"{"global":{}}"#, false)?, None);
        let result = add(r#"{"global":{"ctrl-shift-p":"app.palette"}}"#)?.ok_or(INVALID)?;
        let keys: Value = serde_json::from_str(&result).map_err(|_| INVALID)?;
        assert_eq!(keys["global"]["ctrl-f"], ROOM_SEARCH);
        assert_eq!(keys["global"]["ctrl-shift-p"], "app.palette");
        assert!(add(&result)?.is_none());
        for section in ["global", "layout:cerebro", "terminal"] {
            assert!(add(&json!({(section):{"ctrl-f":"custom"}}).to_string())?.is_none());
        }
        Ok(())
    }
    #[test]
    fn existing_bindings_survive() -> Result<()> {
        let old = json!({"global":{(CHORD):PREVIOUS,"ctrl-b":"custom"}}).to_string();
        let migrated = amended(&old)?.ok_or(INVALID)?;
        assert!(migrated.contains(ACTION) && migrated.contains("custom"));
        assert!(amended(&migrated)?.is_none());
        for section in ["terminal", "global", "layout:main"] {
            let source = json!({(section):{(CHORD):"some.user.action"}}).to_string();
            assert!(amended(&source)?.is_none());
        }
        assert!(amended("{broken").is_err());
        Ok(())
    }
}
