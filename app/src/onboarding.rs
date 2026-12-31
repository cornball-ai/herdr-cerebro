// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Choose only on the first interactive start. Never probe a Core by connecting to it.
#[path = "../launcher/session.rs"]
mod session;
mod welcome;
use crate::{IO, Result, write};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const USAGE: &str = "Usage: cerebro [--install] [--core NAME | --separate]";
const MISSING: &str = "This Core is unavailable or changed. Reopen Cerebro to choose again.";
type Cores = BTreeMap<String, String>;

#[derive(Debug, PartialEq)]
pub enum Request {
    Default,
    Separate,
    Existing(String),
}

impl Request {
    pub fn parse(first: Option<&str>, mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mode = if first == Some("--install") {
            args.next()
        } else {
            first.map(str::to_owned)
        };
        let request = match mode.as_deref() {
            None => Self::Default,
            Some("--core") => {
                Self::Existing(args.next().filter(|s| session::valid(s)).ok_or(USAGE)?)
            }
            Some("--separate") => Self::Separate,
            _ => return Err(USAGE),
        };
        if args.next().is_some() {
            return Err(USAGE);
        }
        Ok(request)
    }
}

fn state() -> Result<PathBuf> {
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))
        .map(|p| p.join("herdr-core"))
        .ok_or(IO)
}

fn identity(dir: &Path) -> Option<String> {
    if !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let file = dir.join("core.json");
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 16384 {
        return None;
    }
    let data: Value = crate::read_json(&file).ok()?;
    let id = data["id"].as_str()?;
    (id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())).then(|| id.to_owned())
}

fn discover(root: &Path) -> Result<Cores> {
    let mut cores = Cores::new();
    let dirs = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(cores),
        Err(_) => return Err(IO),
    };
    for dir in dirs {
        let dir = dir.map_err(|_| IO)?;
        if let Ok(name) = dir.file_name().into_string()
            && session::valid(&name)
            && let Some(id) = identity(&dir.path())
        {
            cores.insert(name, id);
        }
    }
    Ok(cores)
}

fn fresh(root: &Path) -> Result<String> {
    for i in 1..=1000 {
        let name = if i == 1 {
            "cerebro".to_owned()
        } else {
            format!("cerebro-{i}")
        };
        match root.join(&name).symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(name),
            Err(_) => return Err(IO),
            Ok(_) => {}
        }
    }
    Err(IO)
}

pub fn select(
    home: &Path,
    open: &Path,
    mode: Request,
    existing: bool,
    install: bool,
) -> Result<bool> {
    let pin = home.join("core-session");
    if pin.is_symlink() {
        return Err(IO);
    }
    if existing || pin.try_exists().map_err(|_| IO)? || home.join("view.json").is_file() {
        return if mode == Request::Default {
            Ok(true)
        } else {
            Err(
                "This desktop already has a Core. Keep its profile and quit before changing core-session.",
            )
        };
    }
    if install && mode == Request::Default {
        return Ok(true);
    }
    let root = state()?;
    let cores = discover(&root)?;
    let mode = match mode {
        Request::Default if cores.is_empty() => Request::Separate,
        Request::Default => match welcome::pick(open, &cores)? {
            Some(choice) => choice,
            None => return Ok(false),
        },
        other => other,
    };
    let name = match mode {
        Request::Separate => fresh(&root)?,
        Request::Existing(name) => {
            let id = cores.get(&name).ok_or(MISSING)?;
            if identity(&root.join(&name)).as_ref() != Some(id) {
                return Err(MISSING);
            }
            name
        }
        Request::Default => return Err(USAGE),
    };
    write(&pin, name.as_bytes(), 0o600)?;
    Ok(true)
}
