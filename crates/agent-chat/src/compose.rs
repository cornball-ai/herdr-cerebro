// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Use Core's send primitive. Never simulate keyboard input or use the clipboard.
use crate::agent;
use cerebro_core::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use cerebro_core::terminal::{BLOCKED, CORE, Core};

const CHANGED: &str = "The agent changed. Reopen the thread.";

#[derive(Deserialize)]
pub struct Pin {
    address: String,
    machine: String,
    provider: String,
    source: String,
    session: String,
    created: u64,
    pid: u32,
    foreground: Option<u32>,
    point: Option<String>,
}

// Some Codex releases restrict reads of /proc/PID/exe and cwd. Core
// then omits the entire foreground record. Check the controlling terminal
// and the foreground group on the selected host, without reading a screen
// as a command or sending anything. All shell arguments are numeric.
const FOREGROUND: &str = r#"set -eu
root=$1
group=$(ps -p "$root" -o tpgid= | tr -d ' ')
case "$group" in ''|*[!0-9]*) exit 1;; esac
ps -p "$root" -o pid=,sid=,tty=,tpgid=
ps -p "$group" -o pid=,sid=,tty=,tpgid=,pgid=,comm=
head -c 256 "/proc/$group/cmdline" | tr '\000' '\n' | head -n 1
"#;

fn codex_foreground(text: &str, pid: u32) -> Option<u32> {
    let mut lines = text.lines();
    let base = lines.next()?.split_whitespace().collect::<Vec<_>>();
    let child = lines.next()?.split_whitespace().collect::<Vec<_>>();
    let argv0 = lines.next()?.trim_end_matches('\0');
    if base.len() != 4
        || child.len() != 6
        || lines.next().is_some()
        || base[0].parse::<u32>().ok()? != pid
        || base[0] != base[1]
        || base[2] == "?"
        || base[1..4] != child[1..4]
        || child[0] != base[3]
        || child[4] != child[0]
        || child[5] != "codex"
        || argv0.rsplit('/').next() != Some("codex")
    {
        return None;
    }
    child[0].parse::<u32>().ok().filter(|p| *p > 1)
}

impl Pin {
    fn check_foreground(&self) -> Result<()> {
        use std::{
            process::Command,
            time::{Duration, Instant},
        };
        let mut cmd = if self.machine.is_empty() {
            Command::new("/bin/sh")
        } else {
            let mut cmd = cerebro_core::terminal::command()?;
            cmd.args([
                "exec",
                "--on",
                &self.machine,
                "--timeout",
                "4",
                "--",
                "/bin/sh",
            ]);
            cmd
        };
        cmd.args(["-c", FOREGROUND, "foreground", &self.pid.to_string()]);
        let (ok, bytes) =
            cerebro_core::process::capture(cmd, 64 * 1024, Instant::now() + Duration::from_secs(6))
                .map_err(|_| CORE)?;
        if !ok {
            return Err(CORE);
        }
        let pid = codex_foreground(std::str::from_utf8(&bytes).map_err(|_| CORE)?, self.pid)
            .ok_or(CHANGED)?;
        if self.foreground.is_some_and(|expected| pid != expected) {
            return Err(CHANGED);
        }
        Ok(())
    }
    fn verify(&self, t: &Value) -> Result<Option<&'static str>> {
        self.verify_on(t, cfg!(windows) && self.machine.is_empty())
    }

    fn verify_on(&self, t: &Value, windows: bool) -> Result<Option<&'static str>> {
        let (machine, id) = self.address.split_once('/').unwrap_or(("", &self.address));
        let fg = &t["foreground"];
        let app = fg["name"].as_str().unwrap_or_default();
        let provider = |name: &str| {
            name == self.provider || (self.provider == "claude" && name == "claude-code")
        };
        let matches = |name: &str| {
            provider(name)
                || windows
                    && name.rsplit_once('.').is_some_and(|(base, ext)| {
                        ext.eq_ignore_ascii_case("exe") && provider(&base.to_ascii_lowercase())
                    })
        };
        let executable = windows.then(|| app.to_ascii_lowercase());
        let runtime = executable
            .as_deref()
            .and_then(|s| s.strip_suffix(".exe"))
            .unwrap_or(app);
        let agent = matches(app)
            || (matches!(runtime, "node" | "nodejs" | "bun")
                && fg["argv"].as_array().is_some_and(|args| {
                    args.iter().take(3).filter_map(Value::as_str).any(|arg| {
                        arg.split(|c| c == '/' || (windows && c == '\\'))
                            .any(|s| provider(s) || s == format!("{}.js", self.provider))
                    })
                }));
        if self.machine != machine
            || !id.starts_with('t')
            || id.len() < 2
            || !id.bytes().all(|b| b.is_ascii_alphanumeric())
            || t["address"] != self.address
            || t["state"] != "live"
            || t["created_ms"] != self.created
            || t["pid"] != self.pid
            || t["status"]["app"].as_str().is_some_and(|app| !matches(app))
            || (self.provider == "claude"
                && self
                    .foreground
                    .is_none_or(|pid| self.source != pid.to_string()))
        {
            return Err(CHANGED);
        }
        if fg.is_null()
            && self.provider == "codex"
            && t["reported"] == true
            && t["status"]["app"] == "codex"
            && self.source == self.session
        {
            // The /proc fallback only describes Linux hosts. Other local
            // Cores must supply an actual foreground record for a send.
            if self.machine.is_empty() && !cfg!(target_os = "linux") {
                return Err(CORE);
            }
            self.check_foreground()?;
        } else if !agent || self.foreground.is_none_or(|pid| fg["pid"] != pid) {
            return Err(CHANGED);
        }
        match t["status"]["state"]
            .as_str()
            .or_else(|| t["status"].as_str())
        {
            Some("idle") => Ok(Some("idle")),
            Some("working") => Ok(Some("working")),
            None | Some("done") => Ok(None),
            _ => Err(BLOCKED),
        }
    }
    fn current(&self) -> Result<(Core, Value)> {
        Uuid::parse_str(&self.session).map_err(|_| CHANGED)?;
        let result = agent::through(
            vec![
                self.machine.clone(),
                self.provider.clone(),
                self.source.clone(),
                self.session.clone(),
            ],
            self.point.as_deref(),
        )?;
        if self.point.as_ref().is_some_and(|point| {
            !result["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["tool"] == false && row["point"] == point.as_str())
            })
        }) {
            return Err("The selected message changed. Reopen Chat.");
        }
        if result["session"] != self.session {
            return Err(CHANGED);
        }
        let mut core = Core::connect()?;
        let params = json!({"terminal":self.address});
        if self.provider == "codex" {
            let snapshot = core.rpc("terminal.read", json!({"terminal":self.address,"lines":4}))?;
            let mut ids = snapshot["text"]
                .as_str()
                .ok_or(CORE)?
                .lines()
                .rev()
                .take(4)
                .filter_map(|line| line.split_once('·').map(|(id, _)| id.trim()))
                .filter(|id| Uuid::parse_str(id).is_ok());
            if ids.next() != Some(self.session.as_str()) || ids.next().is_some() {
                return Err(CHANGED);
            }
        }
        let current = core.rpc("terminal.get", params)?;
        Ok((core, current))
    }
    pub fn confirm(&self) -> Result<(Core, Option<&'static str>)> {
        let (core, current) = self.current()?;
        Ok((core, self.verify(&current)?))
    }
    fn branch(&self, t: &Value) -> Result<Value> {
        self.verify(t)?;
        if self.machine.is_empty() {
            return Err("Branching requires a remote agent.");
        }
        let session = Uuid::parse_str(&self.session)
            .map_err(|_| CHANGED)?
            .to_string();
        let point = self.point.as_deref().ok_or(CHANGED)?;
        let argv = match self.provider.as_str() {
            "codex" | "claude"
                if point.split_once('-').is_some_and(|(n, h)| {
                    n.parse::<u64>().is_ok_and(|v| v > 0)
                        && h.len() == 16
                        && h.bytes().all(|b| b.is_ascii_hexdigit())
                }) =>
            {
                json!(["chat-branch", session, point, self.provider])
            }
            _ => return Err(CHANGED),
        };
        let folder = t["foreground"]["cwd"]
            .as_str()
            .or_else(|| t["cwd"].as_str())
            .filter(|s| s.starts_with('/') && !s.chars().any(char::is_control))
            .ok_or("Cannot confirm the agent's working directory.")?;
        Ok(json!({"machine":self.machine,"folder":folder,"argv":argv}))
    }
    fn stop(&self, core: &mut Core, t: &Value) -> Result<Value> {
        if self.verify(t)? != Some("working") {
            return Err("This agent is no longer working.");
        }
        // Core sends its own stop key once. No signals, retries or escalation.
        let result = core
            .rpc(
                "terminal.interrupt",
                json!({"terminal":self.address,"timeout":3}),
            )
            .map_err(|_| "Stop unconfirmed. Check Terminal.")?;
        let message = match result["outcome"].as_str() {
            Some("stopped") => "Agent left the working state.",
            Some("exited") => "Agent exited.",
            Some("still_working") => "Stop requested. Agent still working.",
            _ => "Stop requested. Check Terminal.",
        };
        Ok(json!({"message":message}))
    }
}

/// Confirm the live terminal and session before requesting a Matrix mirror.
pub fn verify_pin(raw: &str) -> Result<()> {
    let pin: Pin = serde_json::from_str(raw).map_err(|_| CHANGED)?;
    pin.confirm()?;
    Ok(())
}

pub fn control(action: &str, arg: Option<&str>) -> Result<Value> {
    let pin: Pin = serde_json::from_str(arg.ok_or(CHANGED)?).map_err(|_| CHANGED)?;
    let (mut core, t) = pin.current()?;
    match action {
        "--check-agent" => Ok(json!({"verified":true,"state":pin.verify(&t)?})),
        "--branch" => pin.branch(&t),
        "--stop" => pin.stop(&mut core, &t),
        _ => Err(CHANGED),
    }
}
fn valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 16384
        && !text.chars().any(|c| c.is_control() && c != '\n')
}
pub fn send(id: Result<&str>) -> Result<Value> {
    use crate::transfer;
    use cerebro_core::draft;
    #[cfg(windows)]
    if cerebro_core::gallery_home()?.is_none() {
        return Err("Use Terminal to reply on this desktop.");
    }
    let mut data = draft::take_body(id?)?;
    let pin: Pin = serde_json::from_value(data["pin"].take()).map_err(|_| CHANGED)?;
    let mut text = data["text"].as_str().ok_or(CHANGED)?.to_owned();
    if !data["file"].is_null() {
        if pin.machine.is_empty()
            || text.len() > 12000
            || (!text.trim().is_empty() && !valid(&text))
        {
            return Err("Use a remote agent and a caption under 12 KiB.");
        }
        pin.confirm()?;
        let path = transfer::transfer(&pin.address, &data["file"])?;
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&path);
    }
    if !valid(&text) {
        return Err("Use plain text up to 16 KiB.");
    }
    let (core, status) = pin.confirm()?;
    let mut params = json!({"terminal":pin.address,"text":text});
    if let Some(state) = status {
        params["if"] = json!(state)
    }
    core.submit(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_codex_still_requires_matching_foreground_group_and_tty() {
        let pair = "100 100 pts/4 289\n289 100 pts/4 289 289 codex\n/usr/bin/codex\n";
        assert_eq!(codex_foreground(pair, 100), Some(289));
        for invalid in [
            pair.replacen("pts/4", "pts/1", 1),
            pair.replacen("100 100", "100 111", 1),
            pair.replace("289 289", "288 289"),
            pair.replace("289 codex", "289 bash"),
            pair.replace("/usr/bin/codex", "sh"),
            pair.replace("pts/4", "?"),
            pair.replace("289 100", "289 222"),
            pair.replace("289 289", "289 300"),
        ] {
            assert_eq!(codex_foreground(&invalid, 100), None)
        }
        assert_eq!(codex_foreground(pair, 101), None);
    }
    #[test]
    fn input_controls() {
        assert!(valid("two\nlines"));
        for text in [" ", "\u{1b}[201~", "\r", "\u{3}", "\u{7f}"] {
            assert!(!valid(text))
        }
    }
    #[test]
    fn branch_is_remote_and_keeps_the_selected_message() -> Result<()> {
        let session = Uuid::new_v4().to_string();
        let mut pin = Pin {
            address: "worker/t2".into(),
            machine: "worker".into(),
            provider: "codex".into(),
            source: session.clone(),
            session: session.clone(),
            pid: 2,
            foreground: Some(5),
            point: None,
            created: 42,
        };
        let mut t = json!({"address":pin.address,"state":"live","pid":2,"created_ms":42,
            "foreground":{"pid":5,"name":"codex","cwd":"/a b"},"status":{"app":"codex","state":"idle"}});
        assert!(pin.branch(&t).is_err());
        pin.point = Some("412-deadbeef12345678".into());
        let plan = pin.branch(&t)?;
        assert_eq!(
            plan["argv"],
            json!(["chat-branch", session, "412-deadbeef12345678", "codex"])
        );
        assert_eq!(plan["folder"], "/a b");
        let message = "329-1234deadbeef9876";
        pin.point = Some(message.into());
        pin.provider = "claude".into();
        pin.source = "5".into();
        t["foreground"]["name"] = json!("claude");
        t["status"]["app"] = json!("claude");
        let args = pin.branch(&t)?;
        assert_eq!(
            args["argv"],
            json!(["chat-branch", session, message, "claude"])
        );
        pin.address = "t2".into();
        pin.machine.clear();
        t["address"] = json!("t2");
        assert!(pin.branch(&t).is_err());
        Ok(())
    }
    #[test]
    fn windows_foreground_requires_the_same_agent_and_process() -> Result<()> {
        let pin = Pin {
            address: "t2".into(),
            machine: String::new(),
            source: "5".into(),
            provider: "claude".into(),
            session: String::new(),
            pid: 2,
            foreground: Some(5),
            point: None,
            created: 42,
        };
        let mut t = json!({"address":"t2","state":"live","pid":2,"created_ms":42,
            "foreground":{"pid":5,"name":"Claude.EXE"},"status":{"app":"claude","state":"idle"}});
        assert_eq!(pin.verify_on(&t, false), Err(CHANGED));
        assert_eq!(pin.verify_on(&t, true)?, Some("idle"));
        t["foreground"] = json!({"pid":5,"name":"node.exe",
            "argv":["node.exe",r"C:\Program Files\node_modules\claude-code\cli.js"]});
        assert_eq!(pin.verify_on(&t, false), Err(CHANGED));
        assert_eq!(pin.verify_on(&t, true)?, Some("idle"));
        t["foreground"]["pid"] = json!(6);
        assert_eq!(pin.verify_on(&t, true), Err(CHANGED));
        for name in [
            "powershell.exe",
            "cmd.exe",
            "claude.cmd",
            "other-claude.exe",
            "codex.exe",
        ] {
            t["foreground"] = json!({"pid":5,"name":name});
            assert_eq!(pin.verify_on(&t, true), Err(CHANGED));
        }
        Ok(())
    }
    #[test]
    fn no_shell_switched_or_blocked_target() -> Result<()> {
        let pin = Pin {
            address: "host/t2".into(),
            machine: "host".into(),
            source: "5".into(),
            provider: "claude".into(),
            session: String::new(),
            pid: 2,
            foreground: Some(5),
            point: None,
            created: 42,
        };
        let mut t = json!({"address":"host/t2","state":"live","pid":2,"created_ms":42,"foreground":{"pid":5,"name":"claude"},"status":{"app":"claude","state":"idle"}});
        assert_eq!(pin.verify(&t)?, Some("idle"));
        for (key, v) in [
            ("pid", json!(3)),
            ("created_ms", json!(50)),
            ("address", json!("other/t2")),
            ("status", json!({"state":"blocked"})),
            ("foreground", json!({"pid":5,"name":"bash"})),
            ("foreground", json!({"pid":6,"name":"claude"})),
        ] {
            let old = t[key].take();
            t[key] = v;
            assert!(pin.verify(&t).is_err());
            t[key] = old;
        }
        Ok(())
    }
}
