// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opening and restoring Matrix rooms as Herdr Spaces.
use cerebro_core::{
    IO, Result,
    herdr::{APP, App, MOD},
    read_json, save,
};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Default)]
struct Target {
    space: String,
    tab: Option<String>,
    #[serde(default)]
    chat_only: bool,
}

// Earlier launchers made an explicitly named Terminal alongside Chat. Put
// away just that two-tab layout once. Settling keeps the process recoverable.
fn legacy_terminal<'a>(space: &'a Value, target: &Target) -> Option<&'a str> {
    if target.chat_only || space["id"] != target.space || space.get("machine")? != &Value::Null {
        return None;
    }
    let [chat, other] = space["tabs"].as_array()?.as_slice() else {
        return None;
    };
    let [terminal] = other["terminals"].as_array()?.as_slice() else {
        return None;
    };
    if chat["id"] != *target.tab.as_ref()?
        || chat["name"] != "Chat"
        || !chat["terminals"].as_array()?.is_empty()
        || other["name"] != "Terminal"
        || other["settled"] != false
        || !terminal["app"].is_null()
        || !terminal["sub_agents"].as_array()?.is_empty()
    {
        return None;
    }
    other["id"].as_str()
}

fn add_tab(app: &App<'_>, space: &str) -> Result<String> {
    let args = json!({"space":space,"name":"Chat","mod":"cerebro-direct","focus":true});
    let deadline = Instant::now() + Duration::from_secs(6);
    for _ in 0..25 {
        if Instant::now() >= deadline {
            break;
        }
        match app.command("tab.new", args.clone()) {
            Err(MOD) => sleep(Duration::from_millis(220)),
            result => return result?["tab"].as_str().map(str::to_owned).ok_or(APP),
        }
    }
    Err(MOD)
}

pub fn restore_chats(app: &App<'_>, private: &Path, spaces: &[Value]) -> Result<()> {
    for entry in fs::read_dir(private).map_err(|_| IO)?.flatten() {
        let path = entry.path();
        if path.file_name().is_none_or(|n| n != "space.json")
            && path.extension().is_none_or(|e| e != "space")
        {
            continue;
        }
        let Ok(mut target) = read_json::<Target>(&path) else {
            continue;
        };
        // A tab can disappear between ls and tab.settle. Leave that
        // record alone and continue opening the other rooms.
        if let Some(id) = spaces.iter().find_map(|s| legacy_terminal(s, &target))
            && app.command("tab.settle", json!({"id":id})).is_ok()
        {
            target.chat_only = true;
            save(&path, &target)?;
        }
    }
    Ok(())
}

fn show(app: &App<'_>, path: &Path, title: &str) -> Result<Target> {
    let mut target = if path.try_exists().map_err(|_| IO)? {
        read_json::<Target>(path)?
    } else {
        Target::default()
    };
    let mut spaces = app.start()?;
    let mut placeholder = None;
    // The Core can still be restoring its layout on the first response.
    if !target.space.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(2);
        for _ in 0..12 {
            if Instant::now() >= deadline {
                break;
            }
            if spaces.iter().any(|s| s["id"] == target.space) {
                break;
            }
            sleep(Duration::from_millis(150));
            spaces = app.run(&["ls"])?["spaces"].as_array().ok_or(APP)?.clone();
        }
    }
    let space = spaces.iter().find(|s| s["id"] == target.space);
    if let Some(current) = space {
        if current.get("machine") != Some(&Value::Null) {
            return Err(APP);
        }
        let exists = current["tabs"].as_array().ok_or(APP)?.iter().any(|tab| {
            target.tab.as_ref().is_some_and(|id| tab["id"] == *id)
                && tab["terminals"].as_array().is_some_and(Vec::is_empty)
        });
        if !exists {
            target.tab = None;
        }
    } else {
        // Stock Herdr requires a process for space.new. Never start a login
        // shell. Keep the Space in the background until the mod is ready.
        let home = BaseDirs::new().ok_or(IO)?;
        #[cfg(unix)]
        let argv = json!(["/bin/sleep", "20"]);
        #[cfg(windows)]
        let argv = json!([
            std::env::current_exe()
                .map_err(|_| IO)?
                .to_str()
                .ok_or(IO)?,
            "--room-placeholder"
        ]);
        let result = app.command(
            "space.new",
            json!({"machine":"","name":title,
            "folder":home.home_dir(),"tab":"Opening chat","argv":argv,"focus":false}),
        )?;
        placeholder = Some((
            result["tab"].as_str().ok_or(APP)?.to_owned(),
            result["terminal"].as_str().ok_or(APP)?.to_owned(),
        ));
        target.chat_only = true;
        target.space = result["space"].as_str().ok_or(APP)?.to_owned();
        target.tab = None;
        save(path, &target)?;
    }
    if let Some(tab) = &target.tab {
        app.command("tab.select", json!({"id":tab}))?;
    } else {
        let tab = add_tab(app, &target.space)?;
        target.tab = Some(tab);
        save(path, &target)?;
        if let Some((id, address)) = placeholder {
            // If the user split the temporary tab, leave their new pane alone.
            let world = app.run(&["ls"])?;
            if let Some(tabs) = world["spaces"]
                .as_array()
                .and_then(|spaces| spaces.iter().find(|s| s["id"] == target.space))
                .and_then(|s| s["tabs"].as_array())
                && tabs.iter().any(|t| {
                    t["id"] == id
                        && t["name"] == "Opening chat"
                        && t["terminals"].as_array().is_some_and(
                            |terms| matches!(terms.as_slice(),[term] if term["terminal"]==address),
                        )
                })
            {
                app.command("tab.close", json!({"id":id,"confirmed":true}))?;
            }
        } else {
            app.command("tab.move", json!({"id":target.tab,"index":1}))?;
        }
    }
    Ok(target)
}

pub fn open(app: &App<'_>, private: &Path) -> Result<()> {
    // Preserve the original pinned room on existing desktops. A fresh
    // profile starts with the same room search as Herdr's palette.
    let primary = private.join("direct.json");
    let Ok(b) = read_json::<crate::history::Binding>(&primary) else {
        app.command("mod.open", json!({"name":"cerebro-direct"}))?;
        return Ok(());
    };
    let title = Some(b.label.as_str())
        .filter(|s| !s.is_empty() && !s.contains(['@', '!', ':', '#']))
        .unwrap_or("Matrix");
    show(app, &private.join("space.json"), title).map(|_| ())
}

// Desktop launches often omit ~/.local/bin. Prefer the stock host on
// the existing search path and never look in a terminal's working directory.
fn stock_app(path: &std::ffi::OsStr, home: &Path) -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "herdr-app.exe"
    } else {
        "herdr-app"
    };
    std::env::split_paths(path)
        .chain(std::iter::once(home.join(".local/bin")))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| executable(file))
        .ok_or(APP)
}

fn executable(file: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(windows)]
    file.is_file()
}

// A Finder launch can lack both the CLI symlink and the user's shell PATH.
#[cfg(any(target_os = "macos", test))]
fn mac_bundle(home: &Path, system: &Path) -> Result<PathBuf> {
    [home.join("Applications"), system.to_path_buf()]
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("Herdr.app/Contents/MacOS/Herdr"))
        .find(|file| executable(file))
        .ok_or(APP)
}

// A Start menu shortcut can inherit the PATH from before installation.
#[cfg(any(windows, test))]
fn windows_install(local: &Path) -> Result<PathBuf> {
    let file = local.join("Programs/herdr-app/herdr-app.exe");
    if file.is_absolute() && file.is_file() {
        Ok(file)
    } else {
        Err(APP)
    }
}

// Run outside the serialized Matrix worker. Keep overlapping clicks from
// creating two Spaces for a room that has no saved target yet.
pub async fn select(dir: PathBuf, path: PathBuf, title: String) -> Result<Value> {
    static OPEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let guard = OPEN
        .try_lock()
        .map_err(|_| "A room is already opening. Try again shortly.")?;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let open: PathBuf = if cerebro_core::gallery_home()?.is_some() {
            let path =
                std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
            let home = BaseDirs::new().ok_or(APP)?;
            let host = stock_app(&path, home.home_dir());
            #[cfg(target_os = "macos")]
            let host = host.or_else(|_| mac_bundle(home.home_dir(), Path::new("/Applications")));
            #[cfg(windows)]
            let host = host.or_else(|_| windows_install(home.data_local_dir()));
            host?
        } else {
            read_json(&dir.join("launcher.json"))?
        };
        let target = show(&App(&open), &path, &title)?;
        Ok(json!({"opened":true, "tab":target.tab}))
    })
    .await
    .map_err(|_| APP)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn stalled_herdr_does_not_block_the_runtime() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        cerebro_core::ensure(&dir)?;
        let launcher = dir.join("open");
        fs::write(&launcher, "#!/bin/sh\nexec sleep 12\n").map_err(|_| IO)?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).map_err(|_| IO)?;
        save(&dir.join("launcher.json"), &launcher)?;
        let start = Instant::now();
        let job = tokio::spawn(select(dir.clone(), dir.join("test.space"), "Test".into()));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(job.await.map_err(|_| IO)?, Err(APP));
        assert!(start.elapsed() < Duration::from_secs(9));
        fs::remove_dir_all(dir).map_err(|_| IO)
    }

    #[cfg(unix)]
    #[test]
    fn stock_app_prefers_path_then_uses_local_bin() -> Result<()> {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let local = home.join(".local/bin/herdr-app");
        let other = home.join("herdr-app");
        cerebro_core::ensure(local.parent().ok_or(IO)?)?;
        assert_eq!(stock_app(".".as_ref(), &home), Err(APP));
        for path in [&local, &other] {
            std::os::unix::fs::symlink("/bin/false", path).map_err(|_| IO)?;
        }
        assert_eq!(stock_app(".".as_ref(), &home)?, local);
        assert_eq!(stock_app(home.as_os_str(), &home)?, other);
        fs::remove_dir_all(home).map_err(|_| IO)
    }

    #[test]
    fn start_menu_can_find_a_user_install_without_path() -> Result<()> {
        let local = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert_eq!(windows_install(Path::new(".")), Err(APP));
        assert_eq!(windows_install(&local), Err(APP));
        let binary = local.join("Programs/herdr-app/herdr-app.exe");
        cerebro_core::ensure(binary.parent().ok_or(IO)?)?;
        cerebro_core::write(&binary, b"fixture", 0o700)?;
        assert_eq!(windows_install(&local)?, binary);
        fs::remove_dir_all(local).map_err(|_| IO)
    }

    #[test]
    fn finder_can_start_herdr_without_a_cli_symlink() -> Result<()> {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let system = home.join("System");
        assert_eq!(mac_bundle(&home, &system), Err(APP));
        for dir in [system.clone(), home.join("Applications")] {
            let binary = dir.join("Herdr.app/Contents/MacOS/Herdr");
            cerebro_core::ensure(binary.parent().ok_or(IO)?)?;
            cerebro_core::write(&binary, b"fixture", 0o700)?;
            assert_eq!(mac_bundle(&home, &system)?, binary);
        }
        fs::remove_dir_all(home).map_err(|_| IO)
    }

    #[test]
    fn only_settle_the_old_room_layout_once() {
        let mut target = Target {
            space: "s".into(),
            tab: Some("c".into()),
            chat_only: false,
        };
        let mut space = json!({"id":"s","machine":null,"tabs":[
            {"name":"Chat","id":"c","terminals":[]},
            {"name":"Terminal","id":"t","settled":false,"terminals":[{"app":null,"sub_agents":[]}]}
        ]});
        assert_eq!(legacy_terminal(&space, &target), Some("t"));
        target.chat_only = true;
        assert_eq!(legacy_terminal(&space, &target), None);
        target.chat_only = false;
        space["tabs"][1]["terminals"][0]["app"] = "agent".into();
        assert_eq!(legacy_terminal(&space, &target), None);
        space["tabs"][1]["terminals"][0]["app"] = Value::Null;
        space["tabs"][1]["name"] = "My shell".into();
        assert_eq!(legacy_terminal(&space, &target), None);
    }
}
