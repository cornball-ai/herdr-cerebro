// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(not(any(feature = "matrix", feature = "agent-chat", feature = "replide")))]
compile_error!("Enable matrix, agent-chat or replide.");

mod assets;
mod development;
#[cfg(all(feature = "matrix", feature = "agent-chat", not(feature = "replide")))]
mod gallery;
mod launch;
mod layout;
mod onboarding;
mod shortcuts;

use cerebro_core::{IO, Result, app_home, ensure, read_json, save, write};
use serde_json::{Value, json};
use std::io::IsTerminal;

const NVENC: bool = cfg!(all(
    feature = "nvenc",
    target_os = "linux",
    target_arch = "x86_64"
));

// A switch between variants of the same release must retire the old worker.
#[cfg(feature = "matrix")]
const MATRIX_BUILD: &str = if NVENC {
    concat!(env!("CARGO_PKG_VERSION"), "+nvenc")
} else {
    env!("CARGO_PKG_VERSION")
};

fn command(action: &str, args: impl Iterator<Item = String>) -> Result<Value> {
    // Agent and composer commands can bypass the Matrix worker entirely.
    cerebro_core::check_activation()?;
    #[cfg(feature = "replide")]
    if matches!(action, "--script" | "--save-script") {
        return replide::command(action, args);
    }
    #[cfg(feature = "matrix")]
    if action == "--panel" {
        return cerebro_matrix::service::call(MATRIX_BUILD, args.collect());
    }
    #[cfg(all(feature = "matrix", feature = "agent-chat"))]
    if action == "--share" {
        return cerebro_matrix::mirror::share(
            MATRIX_BUILD,
            args.into_iter().next().as_deref(),
            agent_chat::verify_pin,
        );
    }
    #[cfg(feature = "agent-chat")]
    return agent_chat::read_command(action, args);
    #[cfg(not(feature = "agent-chat"))]
    cerebro_core::composer(action, args.into_iter().next().as_deref())
}

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        #[cfg(all(feature = "matrix", feature = "agent-chat", not(feature = "replide")))]
        Some(
            action @ ("--install-herdr" | "--uninstall-herdr" | "--export-herdr"
            | "--gallery-check"),
        ) => {
            if let Err(message) = gallery::run(action, args) {
                eprintln!("{message}");
                std::process::exit(1);
            }
        }
        Some("--dev") => {
            if let Err(error) = development::start(args) {
                launch::report(error);
                std::process::exit(1);
            }
        }
        Some("--version") => println!("cerebro {}", env!("CARGO_PKG_VERSION")),
        Some("--features") => println!(
            "{}",
            json!({
                "matrix": cfg!(feature = "matrix"), "agent-chat": cfg!(feature = "agent-chat"),
                "replide": cfg!(feature = "replide"),
                "nvenc": NVENC
            })
        ),
        op @ (None | Some("--install" | "--core" | "--separate")) => {
            let install = op == Some("--install");
            let request = onboarding::Request::parse(op, args);
            if let Err(msg) = request.and_then(|choice| launch::open(install, choice)) {
                if install {
                    eprintln!("{msg}");
                } else {
                    launch::report(msg);
                }
                std::process::exit(1);
            }
        }
        #[cfg(feature = "matrix")]
        Some("--worker") => {
            if cerebro_matrix::service::serve(MATRIX_BUILD).is_err() {
                std::process::exit(1);
            }
        }
        Some(action) if !std::io::stdout().is_terminal() => {
            let data = command(action, args).unwrap_or_else(|error| json!({"error":error}));
            println!("{data}");
        }
        _ => eprintln!("Open the desktop shortcut."),
    }
}
