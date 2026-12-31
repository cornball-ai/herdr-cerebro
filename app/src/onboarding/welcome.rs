// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Run the picker in a disposable stock Herdr window. No personal Core,
//! installed mods or Matrix reader runs until the user confirms.
use super::{Cores, Request};
use crate::{IO, Result, ensure, save, write};
use cerebro_core::{draft, herdr::APP, process};
use serde_json::json;
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
};

struct Window(PathBuf);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn core(open: &Path) -> Result<PathBuf> {
    let bundled = open.with_file_name("core").join("hc");
    if bundled.is_file() {
        return Ok(bundled);
    }
    let local = PathBuf::from(env::var_os("HOME").ok_or(IO)?).join(".local/bin/hc");
    Ok(if local.is_file() {
        local
    } else {
        PathBuf::from("hc")
    })
}

fn launch(open: &Path, root: &Path) -> Result<()> {
    let configure = |cmd: &mut Command| {
        cmd.env("XDG_CONFIG_HOME", root)
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("HC_SESSION", "welcome");
        crate::development::desktop_runtime(cmd, root);
    };
    let mut window = Command::new(open);
    configure(&mut window);
    let status = window.status();
    if root.join("state/herdr-core/welcome/core.json").is_file() {
        let mut stop = Command::new(core(open)?);
        configure(&mut stop);
        stop.args(["server", "stop"]);
        process::pipe(stop, &[])?;
    }
    if !status.is_ok_and(|s| s.success()) {
        return Err(APP);
    }
    Ok(())
}

pub(super) fn pick(open: &Path, cores: &Cores) -> Result<Option<Request>> {
    let root = draft::runtime()?.join(format!("welcome-{}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .map_err(|_| IO)?;
    let temp = Window(root);
    let profile = temp.0.join("cerebro/herdr");
    let panel = profile.join("mods/cerebro-welcome");
    ensure(&panel)?;
    ensure(&profile.join("layouts"))?;
    write(
        &panel.join("main.js"),
        include_bytes!("../../mods/cerebro-welcome/main.js"),
        0o600,
    )?;
    write(
        &panel.join("mod.json"),
        include_bytes!("../../mods/cerebro-welcome/mod.json"),
        0o600,
    )?;
    write(&profile.join("core-session"), b"welcome", 0o600)?;
    save(
        &profile.join("shared.json"),
        &json!({"layout":"welcome","frame.welcomed":true}),
    )?;
    save(
        &profile.join("layouts/welcome.json"),
        &json!({
            "id":"root","title":"Cerebro","type":"row","children":[{
                "id":"start","type":"block","content":{"mod":"cerebro-welcome",
                    "props":{"cores":cores.keys().collect::<Vec<_>>()}}
            }]
        }),
    )?;
    launch(open, &temp.0)?;
    let choice = profile.join("choice");
    if !choice.try_exists().map_err(|_| IO)? {
        return Ok(None);
    }
    let selected: Option<String> = crate::read_json(&choice)?;
    Ok(Some(selected.map_or(Request::Separate, Request::Existing)))
}
