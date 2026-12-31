// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drive both real readers with an isolated Core and a synthetic Codex transcript.
#![cfg(all(target_os = "linux", feature = "agent-chat"))]

use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    process::Command,
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const READERS: [&str; 2] = [
    env!("CARGO_BIN_EXE_cerebro"),
    env!("CARGO_BIN_EXE_cerebro-agent-reader"),
];
const SESSION: &str = "22222222-2222-4222-8222-222222222222";
const PROMPT: &str = "First line\n\"Second\" line · 🌽";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let fixture = Self(root);
        let hc = fixture.0.join("hc");
        fs::write(&hc, include_bytes!("fixtures/hc.sh"))?;
        fs::set_permissions(hc, fs::Permissions::from_mode(0o700))?;
        Ok(fixture)
    }

    fn run(&self, reader: &str, op: &str, mode: &str) -> Result<Value> {
        let pin = json!({"address":"worker/t2","machine":"worker","provider":"codex",
            "source":SESSION,"session":SESSION,"created":42,"pid":2,"foreground":5});
        let arg = if op == "--compose" {
            let dir = self.0.join("cerebro");
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
            let id = Uuid::new_v4();
            let body = json!({"pin":pin,"text":PROMPT});
            fs::write(dir.join(format!("{id}.draft")), body.to_string())?;
            id.to_string()
        } else {
            pin.to_string()
        };
        let output = Command::new(reader)
            .env_clear()
            .env("HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0)
            .env("PATH", &self.0)
            .env("HC_SESSION", "fixture")
            .env("SESSION", SESSION)
            .env("MODE", mode)
            .args([op, &arg])
            .output()?;
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn requests(&self) -> Result<Vec<Value>> {
        assert_eq!(fs::read_to_string(self.0.join("connections"))?, "fixture\n");
        let log = fs::read_to_string(self.0.join("requests"))?;
        Ok(log
            .lines()
            .map(serde_json::from_str)
            .collect::<serde_json::Result<_>>()?)
    }
}

#[test]
fn verify_and_send_once_on_the_same_connection() -> Result<()> {
    for reader in READERS {
        let f = Fixture::new()?;
        assert_eq!(f.run(reader, "--compose", "ok")?, json!({"sent":true}));
        let requests = f.requests()?;
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["method"], "terminal.read");
        assert_eq!(
            requests[0]["params"],
            json!({"terminal":"worker/t2","lines":4})
        );
        assert_eq!(requests[1]["method"], "terminal.get");
        assert_eq!(requests[2]["method"], "terminal.send");
        assert_eq!(
            requests[2]["params"],
            json!({"terminal":"worker/t2","if":"idle","text":PROMPT})
        );
    }
    Ok(())
}

#[test]
fn reject_changed_identity_and_never_replay_an_ambiguous_send() -> Result<()> {
    for (mode, count, error) in [
        ("early-eof", 1, "Cannot verify"),
        ("wrong-thread", 1, "agent changed"),
        ("wrong-pid", 2, "agent changed"),
        ("blocked", 3, "Check Terminal for a prompt"),
        ("mismatch", 3, "Check Terminal for a prompt"),
        ("eof", 3, "Delivery unconfirmed"),
        ("oversized", 3, "Delivery unconfirmed"),
        ("stale-id", 3, "Delivery unconfirmed"),
        ("truncated", 3, "Delivery unconfirmed"),
    ] {
        let f = Fixture::new()?;
        let result = f.run(READERS[0], "--compose", mode)?;
        assert!(
            result["error"].as_str().is_some_and(|s| s.contains(error)),
            "{mode}: {result}"
        );
        assert_eq!(f.requests()?.len(), count);
    }
    Ok(())
}

#[test]
fn stop_only_interrupts_a_working_turn_once() -> Result<()> {
    for mode in ["idle", "working", "lost-stop"] {
        let f = Fixture::new()?;
        let result = f.run(READERS[1], "--stop", mode)?;
        let requests = f.requests()?;
        if mode == "idle" {
            assert!(result["error"].is_string());
            assert_eq!(requests.len(), 2);
        } else {
            assert_eq!(requests.len(), 3);
            assert_eq!(requests[2]["method"], "terminal.interrupt");
            assert_eq!(
                requests[2]["params"],
                json!({"terminal":"worker/t2","timeout":3})
            );
            if mode == "lost-stop" {
                assert_eq!(result["error"], "Stop unconfirmed. Check Terminal.");
            } else {
                assert!(
                    result["message"]
                        .as_str()
                        .is_some_and(|s| s.contains("still working"))
                );
            }
        }
    }
    Ok(())
}
