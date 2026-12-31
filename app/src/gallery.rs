// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opt-in integration for the user's existing Herdr installation.
mod files;
mod install;

use crate::{IO, Result, app_home, read_json};
use cerebro_core::gallery::{Access, check_dir};
use files::VERSION;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const USAGE: &str =
    "Usage: cerebro --install-herdr | --uninstall-herdr [--home DIR] [--dry-run] [--backup]";
const PROFILE: &str = "Select an existing stock Herdr directory with --home /absolute/path.";
const MARKER: &str = "private-room/gallery.json";
const LAUNCHER: &str = "private-room/launcher.json";
const MOVED: &str = "The Cerebro package moved or is incomplete. Run ./cerebro --install-herdr from the complete package, then restart Herdr.";

fn package(launcher: &Path) -> Result<()> {
    package_files(
        launcher,
        cerebro_core::package_entry(),
        cfg!(target_os = "linux"),
    )
}

fn package_files(launcher: &Path, entry: &str, player: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = launcher
        .parent()
        .filter(|_| launcher.is_absolute() && launcher.ends_with(entry))
        .ok_or(MOVED)?;
    if root.join("bin").is_symlink()
        || [entry, "bin/chat-observer", "bin/chat-branch"]
            .into_iter()
            .chain(player.then_some("cerebro-media"))
            .any(|name| {
                !root
                    .join(name)
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
    {
        return Err(MOVED);
    }
    Ok(())
}

#[test]
fn mac_install_uses_the_cli_and_both_tools_without_the_linux_launcher() -> Result<()> {
    let dir = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    cerebro_core::ensure(&dir.join("bin"))?;
    let cli = dir.join("cerebro");
    for file in ["cerebro", "bin/chat-observer"] {
        cerebro_core::write(&dir.join(file), b"fixture", 0o700)?;
    }
    assert_eq!(package_files(&cli, "cerebro", false), Err(MOVED));
    cerebro_core::write(&dir.join("bin/chat-branch"), b"fixture", 0o700)?;
    package_files(&cli, "cerebro", false)?;
    assert_eq!(package_files(&cli, "open", true), Err(MOVED));
    let open = dir.join("open");
    cerebro_core::write(&open, b"fixture", 0o700)?;
    assert_eq!(package_files(&open, "open", true), Err(MOVED));
    cerebro_core::write(&dir.join("cerebro-media"), b"fixture", 0o700)?;
    package_files(&open, "open", true)?;
    fs::remove_dir_all(dir).map_err(|_| IO)
}

#[derive(Default)]
struct Options {
    home: Option<PathBuf>,
    dry: bool,
    remove: bool,
    backup: bool,
}

impl Options {
    fn parse(remove: bool, mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut opts = Options {
            remove,
            ..Self::default()
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--home" if opts.home.is_none() => {
                    opts.home = Some(args.next().ok_or(USAGE)?.into())
                }
                "--dry-run" if !opts.dry => opts.dry = true,
                "--backup" if !opts.backup => opts.backup = true,
                _ => return Err(USAGE),
            }
        }
        Ok(opts)
    }

    fn resolve(&self) -> Result<PathBuf> {
        let managed = app_home()?;
        // Stock Herdr uses ~/.config on all three platforms. Its layout
        // does not follow macOS Application Support or Windows AppData.
        let home = stock_profile(
            self.home.clone(),
            env::var_os("HERDR_APP_HOME").map(PathBuf::from),
            env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            env::home_dir(),
        )?;

        if !home.is_absolute() || home.canonicalize().as_ref().ok() != Some(&home) {
            return Err(PROFILE);
        }
        // Damaged UI folders must not prevent revocation. Removal checks
        // each path separately and never follows links into another tree.
        check_dir(&home, Access::Stock)?;
        let private = home.join("private-room");
        if self.remove {
            check_dir(&private, Access::Revoke)?;
        } else {
            check_dir(&private, Access::Private)?;
            for name in ["mods", "layouts"] {
                check_dir(&home.join(name), Access::Stock)?;
            }
        }
        if home == managed
            || managed.canonicalize().is_ok_and(|path| path == home)
            || (!self.remove && !home.join("layouts/main.json").is_file())
            || home.join("private-room/installed.json").exists()
        {
            return Err(PROFILE);
        }
        Ok(home)
    }
}

fn stock_profile(
    selected: Option<PathBuf>,
    herdr: Option<PathBuf>,
    config: Option<PathBuf>,
    user: Option<PathBuf>,
) -> Result<PathBuf> {
    let nonempty = |path: &PathBuf| !path.as_os_str().is_empty();
    selected
        .or_else(|| herdr.filter(nonempty))
        .or_else(|| {
            config
                .filter(nonempty)
                .or_else(|| user.map(|home| home.join(".config")))
                .map(|base| base.join("herdr-app"))
        })
        .ok_or(PROFILE)
}

#[test]
fn stock_profile_follows_herdr_even_outside_linux() {
    let path = |s: &str| Some(PathBuf::from(s));
    assert_eq!(
        stock_profile(path("cli"), path("env"), None, None),
        Ok("cli".into())
    );
    assert_eq!(
        stock_profile(None, path("env"), path("config"), None),
        Ok("env".into())
    );
    assert_eq!(
        stock_profile(None, path(""), path("config"), None),
        Ok("config/herdr-app".into())
    );
    assert_eq!(
        stock_profile(None, None, path(""), path("user")),
        Ok("user/.config/herdr-app".into())
    );
    assert_eq!(stock_profile(None, None, None, None), Err(PROFILE));
}

pub fn run(action: &str, mut args: impl Iterator<Item = String>) -> Result<()> {
    if action == "--gallery-check" {
        let home = cerebro_core::gallery_home()?.ok_or(PROFILE)?;
        let receipt: serde_json::Value = read_json(&home.join(MARKER))?;
        if args.next().as_deref() != Some(VERSION)
            || args.next().as_deref() != home.to_str()
            || receipt["version"] != VERSION
            || args.next().is_some()
        {
            return Err("Reinstall the matching Cerebro release.");
        }
        let path = home.join(LAUNCHER);
        if !path.symlink_metadata().is_ok_and(|meta| meta.is_file())
            || read_json::<PathBuf>(&path)
                .and_then(|p| package(&p))
                .is_err()
        {
            println!("package-missing");
            return Err(MOVED);
        }
        println!("{VERSION}");
        return Ok(());
    }
    if action == "--export-herdr" {
        let out = args
            .next()
            .ok_or("Usage: cerebro --export-herdr NEW_DIRECTORY")?;
        if args.next().is_some() {
            return Err(USAGE);
        }
        return files::export(Path::new(&out));
    }
    let options = Options::parse(action == "--uninstall-herdr", args)?;
    let home = options.resolve()?;
    let lock = fs::File::open(&home).map_err(|_| IO)?;
    lock.try_lock()
        .map_err(|_| "Another installation is using this Herdr profile.")?;
    println!("Herdr profile {}", home.display());
    if !options.remove {
        println!("This enables Agent Chat and access to existing Cerebro Matrix sessions.");
        println!(
            "Trust every mod in this profile. Its other mods can also run the Cerebro helper."
        );
    }
    install::apply(&home, &options)
}
