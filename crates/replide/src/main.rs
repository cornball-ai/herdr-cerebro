// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Standalone Herdr mod helper. Exposes only the editor's three operations.
fn main() {
    let mut args = std::env::args().skip(1);
    let action = args.next().unwrap_or_default();
    if action == "--version" {
        println!("replide {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let response =
        replide::command(&action, args).unwrap_or_else(|error| serde_json::json!({"error":error}));
    println!("{response}");
}
