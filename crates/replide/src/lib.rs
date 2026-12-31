// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Run a selection only in the original foreground console.
use cerebro_core::{Result, draft, terminal::Core};
use serde::Deserialize;
use serde_json::{Value, json};

mod script_file;

pub fn command(action: &str, mut args: impl Iterator<Item = String>) -> Result<Value> {
    match action {
        "--ticket" => draft::ticket(),
        "--script" => script(args.next().as_deref().ok_or("Missing selection.")?),
        "--save-script" => script_file::save(&args.collect::<Vec<_>>()),
        _ => Err("Unknown replide command."),
    }
}

#[derive(Deserialize)]
struct Console {
    address: String,
    created: u64,
    pid: u32,
    foreground: u32,
    program: String,
}

impl Console {
    fn matches(&self, terminal: &Value) -> bool {
        !matches!(self.program.as_str(), "codex" | "claude" | "claude-code")
            && terminal["address"] == self.address
            && terminal["state"] == "live"
            && terminal["created_ms"] == self.created
            && terminal["pid"] == self.pid
            && terminal["foreground"]["pid"] == self.foreground
            && terminal["foreground"]["name"] == self.program
            && terminal["status"].is_null()
    }
}

// A REPL can exit to a shell in the same pane. Check again at dispatch,
// including the foreground process, and never retry an uncertain send.
fn script(id: &str) -> Result<Value> {
    match prepare_script(id) {
        Ok((core, params)) => core.submit(params),
        Err(reason) => Ok(json!({"error": reason, "refused": true})),
    }
}

fn prepare_script(id: &str) -> Result<(Core, Value)> {
    const LOST: &str = "Console changed. Open Script from the intended terminal again.";
    let mut data = draft::take_body(id)?;
    let pin: Console = serde_json::from_value(data["pin"].take()).map_err(|_| LOST)?;
    let text = data["text"].as_str().ok_or(LOST)?;
    if text.contains('\t') && pin.program != "R" {
        return Err("Use spaces here. A tab can trigger console completion.");
    }
    if text.trim().is_empty()
        || text.len() > 16384
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("Select up to 16 KiB of code without terminal controls.");
    }
    let mut core = Core::connect()?;
    let current = core.rpc("terminal.get", json!({"terminal":pin.address}))?;
    if !pin.matches(&current) {
        return Err(LOST);
    }
    Ok((core, json!({"terminal":pin.address,"text":text})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_stays_with_the_original_repl() {
        let pin = Console {
            address: "box/t1".into(),
            created: 123,
            pid: 10,
            foreground: 11,
            program: "R".into(),
        };
        let original = json!({"address":"box/t1","state":"live","created_ms":123,
            "pid":10,"foreground":{"pid":11,"name":"R"}});
        assert!(pin.matches(&original));
        for (key, changed) in [
            ("address", json!("t1")),
            ("created_ms", json!(456)),
            ("pid", json!(12)),
            ("foreground", json!({"pid":10,"name":"bash"})),
            ("foreground", json!({"pid":13,"name":"R"})),
            ("foreground", Value::Null),
            ("status", json!({"state":"idle"})),
            ("state", json!("finished")),
        ] {
            let mut other = original.clone();
            other[key] = changed;
            assert!(!pin.matches(&other));
        }
    }
}
