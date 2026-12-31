// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reuse Cerebro2's inventory IDs and the host's existing opt-in mirror
//! operation. Never promote a room based on a display name or a single event.
use crate::{Result, service};
use serde::Deserialize;
use serde_json::{Value, json};
use std::process::Command;

const FAILED: &str = "The host could not confirm this mirror. Check that its Cerebelo helper supports sessions chat-binding.";
// Resolve this on the agent host. A separate install can coexist with an
// older Cerebelo used by the host's other processes.
const LOOKUP: &str = r#"p="$HOME/.local/libexec/cerebro/cerebelo"
if [ ! -x "$p" ]; then p="$HOME/.local/bin/cerebelo"; fi
exec "$p" sessions chat-binding "$1""#;
const CHANGED: &str = "The agent or Matrix account changed. Select this session again.";
const INVITE: &str = "Check your Matrix invitations and accept the room, then check again.";

#[derive(Clone, Deserialize)]
pub struct Target {
    machine: String,
    provider: String,
    session: String,
}
// Network and host work run outside the serialized desktop sync worker.
pub fn share(build: &str, arg: Option<&str>, verify: fn(&str) -> Result<()>) -> Result<Value> {
    let raw = arg.ok_or(CHANGED)?;
    let target: Target = serde_json::from_str(raw).map_err(|_| CHANGED)?;
    let request = |action: &str, arg: String| {
        service::call(
            build,
            vec![action.into(), String::new(), String::new(), arg],
        )
    };
    let account = request("mirror-owner", String::new())?;
    if account["error"].is_string() {
        return Ok(account);
    }
    let owner = account["owner"].as_str().ok_or(CHANGED)?;
    let id = hash(&format!("{}\n{}", target.provider, target.session))?;
    verify(raw)?;
    let room = match target.lookup(owner, &id)? {
        Some(room) => Some(room),
        None => target.start(owner, &id)?,
    };
    let Some(room) = room else {
        return Ok(json!({"pending":true}));
    };
    request(
        "mirror-verify",
        json!({"id":id,"room":room,"owner":owner}).to_string(),
    )
}
impl Target {
    fn shell(&self, start: bool) -> Result<Command> {
        let remote = !self.machine.is_empty();
        let mut cmd = if cfg!(target_os = "linux") {
            // Keep the Linux process-group timeout for installed host scripts.
            let mut cmd = Command::new("/usr/bin/timeout");
            cmd.args(if start {
                ["--kill-after=2", "28"]
            } else {
                ["--kill-after=1", "10"]
            });
            cmd.arg(if remote { "hc" } else { "/bin/sh" });
            cmd
        } else if remote {
            cerebro_core::terminal::command().map_err(|_| FAILED)?
        } else if cfg!(unix) {
            Command::new("/bin/sh")
        } else {
            return Err(FAILED);
        };
        if remote {
            cmd.args([
                "exec",
                "--on",
                &self.machine,
                "--timeout",
                if start { "26" } else { "8" },
            ]);
            if start {
                cmd.arg("--stdin");
            }
            cmd.args(["--", "/bin/sh"]);
        }
        Ok(cmd)
    }

    pub fn lookup(&self, owner: &str, id: &str) -> Result<Option<String>> {
        let mut cmd = self.shell(false)?;
        cmd.args(["-c", LOOKUP, "lookup", id]);
        let raw = pipe(cmd, b"", 12)?;
        let reply: Value = serde_json::from_slice(&raw).map_err(|_| FAILED)?;
        if matches!(
            reply["status"].as_str(),
            Some("missing" | "unbound" | "unavailable")
        ) {
            return Ok(None);
        }
        result(&reply, owner, id)
    }

    pub fn start(&self, owner: &str, id: &str) -> Result<Option<String>> {
        let mut cmd = self.shell(true)?;
        cmd.args(["-c", r#"exec "$HOME/.local/bin/cerebelo-mirror-session""#]);
        let data = json!({"owner":owner,"provider":self.provider,"id":id,"native_id":self.session});
        let raw = pipe(cmd, data.to_string().as_bytes(), 32)?;
        let reply: Value = serde_json::from_slice(&raw).map_err(|_| FAILED)?;
        result(&reply, owner, id)
    }
}

fn pipe(cmd: Command, data: &[u8], seconds: u64) -> Result<Vec<u8>> {
    cerebro_core::process::pipe_for(cmd, data, std::time::Duration::from_secs(seconds))
        .map_err(|_| FAILED)
}

fn hash(text: &str) -> Result<String> {
    cerebro_core::process::sha256(text.as_bytes()).map_err(|_| FAILED)
}

fn result(reply: &Value, owner: &str, id: &str) -> Result<Option<String>> {
    if reply["owner"] != owner || reply["id"] != id || !reply["root"].is_null() {
        return Err(FAILED);
    }
    if reply["status"] == "pending" {
        return Ok(None);
    }
    if reply["status"] != "bound" {
        return Err(FAILED);
    }
    if reply["replies"] == "invite" {
        return Err(INVITE);
    }
    let room = reply["room"].as_str().ok_or(FAILED)?;
    matrix_sdk::ruma::RoomId::parse(room).map_err(|_| FAILED)?;
    Ok(Some(room.to_owned()))
}

pub fn matches(create: &Value, owner: &str, id: &str) -> Result<bool> {
    let Some(sender) = create["sender"].as_str() else {
        return Ok(false);
    };
    let Some(marker) = create["content"]["ai.cornball.transcript"]
        .as_str()
        .filter(|s| s.len() == 64)
    else {
        return Ok(false);
    };
    if sender == owner || !create["content"]["type"].is_null() {
        return Ok(false);
    }
    Ok(marker == hash(&format!("matrix-transcript-v1\n{sender}\n{owner}\n{id}"))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn only_remote_starts_forward_input_to_the_agent_host() -> Result<()> {
        let mut target = Target {
            machine: "host".into(),
            provider: "codex".into(),
            session: "fixture".into(),
        };
        for start in [false, true] {
            let cmd = target.shell(start)?;
            let args: Vec<_> = cmd.get_args().collect();
            assert_eq!(args.iter().any(|arg| *arg == "--stdin"), start);
            assert_eq!(args.last().and_then(|a| a.to_str()), Some("/bin/sh"));
        }
        target.machine.clear();
        assert!(!target.shell(true)?.get_args().any(|arg| arg == "--stdin"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn lookup_uses_the_hosts_installed_helper() -> std::io::Result<()> {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let home = std::env::temp_dir().join(format!("mirror test {}", uuid::Uuid::new_v4()));
        fs::create_dir(&home)?;
        let run = || {
            Command::new("/bin/sh")
                .args(["-c", LOOKUP, "lookup", "one argument"])
                .env_clear()
                .env("HOME", &home)
                .output()
        };
        let install = |dir: &str, output: &str| -> std::io::Result<()> {
            let bin = home.join(dir);
            fs::create_dir_all(&bin)?;
            let path = bin.join("cerebelo");
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\n[ \"$#\" = 3 ] && [ \"$1\" = sessions ] && \
                         [ \"$2\" = chat-binding ] && [ \"$3\" = 'one argument' ] && printf {output}\n"
                ),
            )?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        };
        assert!(!run()?.status.success());
        install(".local/bin", "default")?;
        assert_eq!(run()?.stdout, b"default");
        install(".local/libexec/cerebro", "dedicated")?;
        assert_eq!(run()?.stdout, b"dedicated");
        fs::remove_dir_all(home)
    }

    #[test]
    fn scope_includes_owner_relay_and_session() -> Result<()> {
        let mut create = json!({"sender":"relay","content":{"ai.cornball.transcript":
            hash("matrix-transcript-v1\nrelay\nowner\none")?}});
        assert!(matches(&create, "owner", "one")?);
        assert!(!matches(&create, "other", "one")?);
        assert!(!matches(&create, "owner", "two")?);
        create["sender"] = json!("other");
        assert!(!matches(&create, "owner", "one")?);
        Ok(())
    }
    #[test]
    fn host_can_only_return_the_requested_room_scope() -> Result<()> {
        let mut reply =
            json!({"status":"bound","owner":"me","id":"one","room":"!room:example.org"});
        assert_eq!(
            result(&reply, "me", "one")?.as_deref(),
            Some("!room:example.org")
        );
        assert!(result(&reply, "other", "one").is_err());
        assert!(result(&reply, "me", "two").is_err());
        reply["root"] = json!("thread");
        assert!(result(&reply, "me", "one").is_err());
        reply["root"] = Value::Null;
        reply["status"] = json!("pending");
        assert!(result(&reply, "me", "one")?.is_none());
        Ok(())
    }
}
