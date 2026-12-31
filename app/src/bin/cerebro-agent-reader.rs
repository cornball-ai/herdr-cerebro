// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Standalone mod entry point. No Matrix account, config, or worker.
use std::io::IsTerminal;

fn main() {
    let mut args = std::env::args().skip(1);
    if std::io::stdout().is_terminal() {
        eprintln!("Open Agent Chat from Herdr.");
        std::process::exit(2);
    }
    let action = args.next().unwrap_or_default();
    let result = agent_chat::read_command(&action, args)
        .unwrap_or_else(|error| serde_json::json!({"error":error}));
    println!("{result}");
}
