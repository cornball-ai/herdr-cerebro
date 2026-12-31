// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Run the real reader with an isolated Claude process record and synthetic journal.
use agent_chat::{Transcript, notifications};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Profile(PathBuf);

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn claude_pid_resolves_one_journal_and_preserves_tool_boundaries() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("observer-claude-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let Profile(ref root) = Profile(dir);
    let id = "12345678-abcd-4abc-9999-0123456789ab";
    let project = root.join("projects/sample");
    fs::create_dir_all(&project)?;
    fs::create_dir(root.join("sessions"))?;
    fs::write(
        root.join("sessions/42.json"),
        json!({"pid":42,"sessionId":id}).to_string(),
    )?;
    let file = project.join(format!("{id}.jsonl"));
    let rows = [
        json!({"sessionId":id,"type":"user","message":{"role":"user","content":"Check"}}),
        json!({"sessionId":id,"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":"a","name":"Read","input":{"file_path":"lib.rs"}}
        ]}}),
        json!({"sessionId":id,"type":"user","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"a","content":"private output"}
        ]}}),
        json!({"sessionId":id,"type":"assistant","message":{"role":"assistant","content":"Done"}}),
    ];
    let records = rows.map(|row| format!("{row}\n")).concat();
    fs::write(&file, &records)?;
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_chat-observer"))
            .env_remove("HOME")
            .env_remove("USERPROFILE")
            .env("CLAUDE_CONFIG_DIR", root)
            .args(["claude", "42"])
            .output()
    };
    let output = run()?;
    let relative = Command::new(env!("CARGO_BIN_EXE_chat-observer"))
        .current_dir(root)
        .env("CLAUDE_CONFIG_DIR", ".")
        .args(["claude", "42"])
        .output()?;
    assert!(!relative.status.success());
    assert!(relative.stdout.is_empty());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private output"));
    let mut transcript = Transcript::default();
    for note in notifications(&output.stdout[..], Some(id.to_owned())) {
        transcript.accept(&note).expect("valid observer frame");
    }
    assert!(transcript.ready());
    let [question, tool, answer] = transcript.rows() else {
        panic!("expected three rows")
    };
    assert_eq!(question["text"], "Check");
    assert_eq!(tool["tool"]["details"], json!(["lib.rs"]));
    assert_eq!(tool["tool"]["status"], "completed");
    assert_eq!(answer["text"], "Done");
    assert_eq!(fs::read_to_string(&file)?, records);

    let other = root.join("projects/other");
    fs::create_dir(&other)?;
    fs::copy(&file, other.join(format!("{id}.jsonl")))?;
    let ambiguous = run()?;
    assert!(!ambiguous.status.success());
    assert!(ambiguous.stdout.is_empty());
    Ok(())
}
