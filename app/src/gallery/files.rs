// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Build the install and Gallery copy from one inventory.
use crate::{IO, Result, assets, layout, shortcuts};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub type Files = BTreeMap<String, Vec<u8>>;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const ENTRY: &str = include_str!("../../gallery/entry.js");
const LAYOUT: &[u8] = include_bytes!("../../../desktop/defaults/layouts/main.json");

pub fn content() -> Result<Files> {
    let mut files = Files::new();
    for (name, file, data) in assets::gallery_files() {
        let key = format!("mods/{name}/{file}");
        if file == "main.js" && name != "cerebro-tabs" {
            let mut entry = format!("{ENTRY}\nconst release = \"{VERSION}\";\n");
            if matches!(name, "cerebro-agent" | "cerebro-views") {
                entry.push_str(
                    "import { useGalleryHelper } from './modes.js';\nuseGalleryHelper();\n",
                );
            }
            files.insert(key, entry.into_bytes());
            files.insert(format!("mods/{name}/surface.js"), data.to_vec());
        } else {
            files.insert(key, data.to_vec());
        }
    }
    let main = serde_json::from_slice(LAYOUT).map_err(|_| IO)?;
    files.insert(
        "layouts/cerebro.json".into(),
        bytes(&layout::from_main(main)?)?,
    );
    Ok(files)
}

pub fn bytes(value: &Value) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|_| IO)
}

pub fn keys() -> Result<Value> {
    let seed = include_str!("../../launcher/keys.json");
    let source = shortcuts::navigation(seed)?.ok_or(IO)?;
    let mut data: Value = serde_json::from_str(&source).map_err(|_| IO)?;
    let mut section = data["layout:cerebro"].take();
    section["ctrl-f"] = json!("mod.open:cerebro-direct");
    section["ctrl-shift-space"] = json!("cerebro-views.toggle");
    Ok(section)
}

pub fn export(dir: &Path) -> Result<()> {
    let mut files = content()?;
    files.insert(
        "preview.png".into(),
        include_bytes!("../../preview.png").to_vec(),
    );
    files.insert(
        "keys.json".into(),
        bytes(&json!({"layout:cerebro": keys()?}))?,
    );
    files.insert("LICENSE".into(), include_bytes!("../../LICENSE").to_vec());
    let template = if cfg!(feature = "calls") {
        include_str!("../../gallery/README.md.in")
    } else {
        include_str!("../../gallery/preview.md.in")
    };
    let guide = template.replace("@VERSION@", VERSION);
    files.insert("README.md".into(), guide.into_bytes());
    let recipe = include_str!("../../gallery/RECIPE.md");
    files.insert(
        "RECIPE.md".into(),
        format!("{recipe}\nPackage version {VERSION}.\n").into_bytes(),
    );
    std::fs::create_dir(dir).map_err(|_| "Choose a new directory for the Gallery files.")?;
    for (key, data) in files {
        let file = dir.join(key);
        crate::ensure(file.parent().ok_or(IO)?)?;
        crate::write(&file, &data, 0o600)?;
    }
    Ok(())
}
