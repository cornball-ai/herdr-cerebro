// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{IO, Result, app_home, ensure};
use cerebro_core::herdr::{APP, App};
use serde_json::json;
use std::{env, fs::File, os::unix::fs::OpenOptionsExt, process::Command};

pub fn open(install_only: bool, choice: crate::onboarding::Request) -> Result<()> {
    let exe = env::current_exe().map_err(|_| APP)?;
    let open = exe.parent().ok_or(APP)?.join("open");
    if !open.is_file() {
        return Err(APP);
    }
    let home = app_home()?;
    let private = home.join("private-room");
    if private.is_symlink() {
        return Err(IO);
    }
    ensure(&private)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(private.join("launch.lock"))
        .map_err(|_| IO)?;
    if lock.try_lock().is_err() {
        return if install_only {
            Err("Another Cerebro installer is running. Try again when it finishes.")
        } else {
            Ok(())
        };
    }
    crate::assets::check_links(&home, &private)?;
    let keys = home.join("keys.json");
    let layout = home.join("layouts/cerebro.json");
    if keys.is_symlink() || home.join("layouts").is_symlink() || layout.is_symlink() {
        return Err(IO);
    }
    let existing = layout.try_exists().map_err(|_| IO)?;
    if !crate::onboarding::select(&home, &open, choice, existing, install_only)? {
        return Ok(());
    }
    // Validate all personal files before replacing any package files.
    let prepare = || {
        let keys = crate::shortcuts::prepare(&keys, &open.with_file_name("keys.json"))?;
        let tree = if existing {
            crate::layout::prepare(&home)
                .map_err(|_| "Could not read layouts/cerebro.json. Kept the existing layout.")?
        } else {
            None
        };
        crate::assets::install(&home, &private, &exe)?;
        Ok((keys, tree))
    };
    let app = App(&open);
    let (plan, tree) = match prepare() {
        Ok(plans) => plans,
        Err(message) if !install_only && message != IO && message != crate::assets::UNSAFE => {
            report(&format!(
                "{message} Opening Herdr with the existing profile."
            ));
            return app.start().map(|_| ());
        }
        Err(e) => return Err(e),
    };
    cerebro_core::save(&private.join("launcher.json"), &open)?;
    if let Some(plan) = plan {
        plan.apply(&keys)?;
    }
    if let Some(tree) = &tree {
        crate::save(&layout, tree)?;
    }
    if install_only {
        return Ok(());
    }
    #[cfg(not(feature = "matrix"))]
    app.start()?;
    #[cfg(feature = "matrix")]
    if cerebro_matrix::launch::restore_chats(&app, &private, &app.start()?).is_err() {
        eprintln!("Could not update all previous room tabs. Continuing startup.");
    }
    let created = if !existing && let Some(first) = crate::layout::prepare(&home)? {
        crate::save(&layout, &first)?;
        true
    } else {
        tree.is_some()
    };
    if created
        && matches!(
            app.run(&["status"])?["layout"].as_str(),
            Some("main" | "cerebro")
        )
    {
        app.command("layout.switch", json!({"name":"cerebro"}))?;
    }
    #[cfg(feature = "matrix")]
    cerebro_matrix::launch::open(&app, &private)?;
    Ok(())
}

pub fn report(message: &str) {
    eprintln!("{message}");
    let _ = Command::new("notify-send")
        .args(["Cerebro", message])
        .spawn();
}
