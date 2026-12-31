// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! In a new agent tab, fork through one selected agent record. Never modify
//! the source journal or substitute the unbounded fork on an error.
use agent_chat::boundaries::{RECORD, agent_home, claude_path, codex_path, point, uuid};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

// Both files belong in the agent's own private profile. On Windows they
// inherit the directory's ACL. Never put a transcript in a shared temp dir.
fn new_journal(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

struct Snapshot(PathBuf);
impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn snapshot(home: &Path, provider: &str, id: &str, mark: &str) -> Result<Snapshot> {
    let (offset, _) = mark.split_once('-').context("Missing branch point")?;
    let end: u64 = offset.parse()?;
    let path = match provider {
        "codex" => codex_path(home, id)?,
        "claude" => claude_path(home, id)?,
        _ => bail!("Unsupported agent"),
    };
    let mut journal = fs::File::open(path)?;
    ensure!(
        end > 0 && end <= journal.metadata()?.len(),
        "The journal changed"
    );
    let file = home.join(format!(".cerebro-fork-{}-{id}.jsonl", std::process::id()));
    let mut out = new_journal(&file)?;
    let snap = Snapshot(file);
    let mut src = (&mut journal).take(end);
    ensure!(io::copy(&mut src, &mut out)? == end, "Incomplete journal");
    drop(out);
    let mut bounded = fs::File::open(&snap.0)?;
    let start = end.saturating_sub(RECORD + 2);
    bounded.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![];
    bounded.read_to_end(&mut bytes)?;
    ensure!(bytes.pop() == Some(b'\n'), "Expected a completed message");
    let at = match bytes.iter().rposition(|b| *b == b'\n') {
        Some(pos) => pos + 1,
        None if start == 0 && provider == "claude" => 0,
        None => bail!("Missing journal header"),
    };
    let line = &bytes[at..];
    ensure!(point(end, line) == mark, "The selected message changed");
    let record: Value = serde_json::from_slice(line)?;
    ensure!(
        agent_chat::journal::updates(&record, provider, id)
            .iter()
            .any(|v| matches!(
                v["sessionUpdate"].as_str(),
                Some("user_message_chunk" | "agent_message_chunk")
            )),
        "Expected a user or assistant message"
    );
    Ok(snap)
}

#[cfg(any(windows, test))]
fn windows_program(name: &str, dirs: impl Iterator<Item = PathBuf>) -> Result<PathBuf> {
    ensure!(matches!(name, "claude" | "codex"), "Unsupported agent");
    for dir in dirs.filter(|p| p.is_absolute()) {
        for ext in ["exe", "cmd"] {
            let path = dir.join(format!("{name}.{ext}"));
            if path.is_file() {
                // Windows runs npm shims through cmd.exe. Decline paths with
                // shell expansion, even though arguments are fixed or UUIDs.
                if ext == "cmd" {
                    let text = path.to_str().context("Unsupported npm path")?;
                    ensure!(
                        !text.contains(['%', '!', '"', '\r', '\n']),
                        "Unsafe npm path"
                    );
                }
                return Ok(path);
            }
        }
    }
    bail!("No {name} executable or npm command on PATH")
}

fn agent(name: &str) -> Result<Command> {
    #[cfg(windows)]
    {
        let path = env::var_os("PATH").context("Missing PATH")?;
        Ok(Command::new(windows_program(
            name,
            env::split_paths(&path),
        )?))
    }
    #[cfg(unix)]
    {
        Ok(Command::new(name))
    }
}

// The app server owns ID generation, ancestry, index registration and replay.
// It sees only the selected prefix. No turn is submitted.
fn fork(path: &Path, id: &str) -> Result<String> {
    let mut child = agent("codex")?
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("No app server input")?;
    let output = child.stdout.take().context("No app server output")?;
    let (tx, rx) = mpsc::sync_channel(1);
    let req = json!({"id":2,"method":"thread/fork","params":{"threadId":id,"path":path,"excludeTurns":true}});
    std::thread::spawn(move || {
        let exchange = || -> Result<String> {
            let mut reader = BufReader::new(output);
            let mut send = |v: Value| -> Result<()> {
                writeln!(input, "{v}")?;
                input.flush()?;
                Ok(())
            };
            send(
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"cerebro","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}}),
            )?;
            let mut initialized = false;
            loop {
                let mut line = String::new();
                ensure!(
                    reader.read_line(&mut line)? > 0,
                    "Codex exited before completing the fork"
                );
                let reply: Value = serde_json::from_str(&line)?;
                if reply["id"] == 1 && !initialized {
                    ensure!(reply["result"].is_object(), "Codex initialization failed");
                    initialized = true;
                    send(json!({"method":"initialized"}))?;
                    send(req.clone())?;
                } else if reply["id"] == 2 && initialized {
                    return Ok(reply["result"]["thread"]["id"]
                        .as_str()
                        .context("Codex rejected this branch point")?
                        .to_owned());
                }
            }
        };
        let _ = tx.send(exchange());
    });
    let response = rx.recv_timeout(Duration::from_secs(30));
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
    }
    let _ = child.wait();
    let next = response.context("No answer from Codex")??;
    ensure!(uuid(&next) && next != id, "No new thread");
    Ok(next)
}

#[cfg(unix)]
fn resume(command: &mut Command, _journal: Option<Snapshot>) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // Keep Herdr's foreground PID and roll back a failed launch.
    Err(command.exec().into())
}

#[cfg(windows)]
fn resume(command: &mut Command, journal: Option<Snapshot>) -> Result<()> {
    let mut child = command.spawn()?;
    // Once the agent starts, even an unsuccessful exit can leave messages.
    // Its journal belongs to the user from this point on.
    std::mem::forget(journal);
    let status = child.wait()?;
    std::process::exit(status.code().unwrap_or(1))
}

// Interactive Claude ignores --resume-session-at, and --fork-session only
// writes its journal on the next turn. Start a separate session file now so
// the observer can read it immediately, even before the first prompt.
fn claude_fork(home: &Path, id: &str, snap: Snapshot) -> Result<(String, Snapshot)> {
    // The reader already has UUID v4 support. Minimal Linux host tools
    // can continue using the kernel without pulling in desktop libraries.
    #[cfg(feature = "reader")]
    let next = ::uuid::Uuid::new_v4().to_string();
    #[cfg(not(feature = "reader"))]
    let next = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned();
    ensure!(uuid(&next) && next != id);
    let path = claude_path(home, id)?.with_file_name(format!("{next}.jsonl"));
    let mut out = new_journal(&path)?;
    let guard = Snapshot(path);
    for line in BufReader::new(fs::File::open(&snap.0)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let mut row: Value = serde_json::from_str(&line)?;
        // Keep the original message IDs, parent links and message bodies.
        if row["sessionId"] == id {
            row["sessionId"] = json!(next);
        }
        serde_json::to_writer(&mut out, &row)?;
        writeln!(out)?;
    }
    out.sync_all()?;
    Ok((next, guard))
}

fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("--version") {
        println!("chat-branch {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = env::args().skip(1);
    let Some((id, mark)) = args.next().zip(args.next()) else {
        bail!("Select a message in Chat")
    };
    let provider = args.next().unwrap_or_else(|| "codex".to_owned());
    ensure!(args.next().is_none() && uuid(&id), "Invalid session");
    let home = agent_home(&provider)?;
    let snap = snapshot(&home, &provider, &id, &mark)?;
    if provider == "claude" {
        let (next, journal) = claude_fork(&home, &id, snap)?;
        return resume(agent("claude")?.args(["--resume", &next]), Some(journal));
    }
    let next = fork(&snap.0, &id)?;
    drop(snap);
    resume(agent("codex")?.args(["resume", &next]), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolve_native_or_npm_agent_in_absolute_path_order() -> Result<()> {
        let dir = env::temp_dir().join(format!("chat tools {}", std::process::id()));
        fs::create_dir(&dir)?;
        let shim = dir.join("codex.cmd");
        let native = dir.join("codex.exe");
        let other = dir.join("other");
        fs::create_dir(&other)?;
        let second = other.join("codex.exe");
        fs::write(&second, "")?;
        fs::write(&shim, "")?;
        let dirs = || [PathBuf::from("."), dir.clone(), other.clone()].into_iter();
        assert_eq!(windows_program("codex", dirs())?, shim);
        fs::write(&native, "")?;
        assert_eq!(windows_program("codex", dirs())?, native);
        assert!(windows_program("../codex", dirs()).is_err());
        assert!(windows_program("claude", dirs()).is_err());
        let special = dir.join("%TEMP%");
        fs::create_dir(&special)?;
        fs::write(special.join("claude.cmd"), "")?;
        assert!(windows_program("claude", std::iter::once(special.clone())).is_err());
        fs::remove_file(special.join("claude.cmd"))?;
        fs::remove_dir(special)?;
        for file in [shim, native, second] {
            fs::remove_file(file)?;
        }
        fs::remove_dir(other)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn a_failed_launch_rolls_back_only_the_new_journal() -> Result<()> {
        let dir = env::temp_dir().join(format!("chat-spawn-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("selected.jsonl");
        let mut file = new_journal(&path)?;
        writeln!(file, "selected")?;
        drop(file);
        assert!(new_journal(&path).is_err());
        assert_eq!(fs::read_to_string(&path)?, "selected\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
        }
        let mut missing = Command::new(dir.join("absent"));
        assert!(resume(&mut missing, Some(Snapshot(path.clone()))).is_err());
        assert!(!path.exists());
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn first_claude_prompt_needs_no_header() -> Result<()> {
        let id = "ee0953c6-fceb-496b-8920-c38bfeef3001";
        let dir = env::temp_dir().join(format!("chat-claude-{}", std::process::id()));
        let project = dir.join("projects").join("fixture");
        fs::create_dir(&dir)?;
        fs::create_dir_all(&project)?;
        let line =
            json!({"type":"user","sessionId":id,"message":{"role":"user","content":"first"}})
                .to_string();
        let prefix = format!("{line}\n");
        let source = project.join(format!("{id}.jsonl"));
        let original = format!("{prefix}{}\n", line.replace("first", "later"));
        fs::write(&source, &original)?;
        let key = point(prefix.len() as u64, line.as_bytes());
        let snap = snapshot(&dir, "claude", id, &key)?;
        assert_eq!(fs::read_to_string(&snap.0)?, prefix);
        assert_eq!(fs::read_to_string(&source)?, original);
        let (new_id, branch) = claude_fork(&dir, id, snap)?;
        let copied: Value = serde_json::from_reader(fs::File::open(&branch.0)?)?;
        assert_eq!(copied["sessionId"], new_id);
        assert_eq!(copied["message"]["content"], "first");
        assert_eq!(fs::read_to_string(&source)?, original);
        drop(branch);
        fs::remove_file(source)?;
        fs::remove_dir(project)?;
        fs::remove_dir(dir.join("projects"))?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn fork_excludes_later_messages_and_rejects_stale_selection() -> Result<()> {
        let id = "ee0953c6-fceb-496b-8920-c38bfeef3000";
        let dir = env::temp_dir().join(format!("chat-branch-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let sessions = dir.join("sessions");
        fs::create_dir(&sessions)?;
        let head = json!({"type":"session_meta","payload":{"id":id}});
        let line=json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"selected"}]}}).to_string();
        let prefix = format!("{head}\n{line}\n");
        let original = format!("{prefix}{}\n", line.replace("selected", "later"));
        let source = sessions.join(format!("rollout-test-{id}.jsonl"));
        fs::write(&source, &original)?;
        let key = point(prefix.len() as u64, line.as_bytes());
        let snap = snapshot(&dir, "codex", id, &key)?;
        assert_eq!(fs::read_to_string(&snap.0)?, prefix);
        assert_eq!(fs::read_to_string(&source)?, original);
        let path = snap.0.clone();
        drop(snap);
        assert!(!path.exists());
        fs::write(&source, original.replace("selected", "replaced"))?;
        assert!(snapshot(&dir, "codex", id, &key).is_err());
        assert!(!path.exists());
        fs::remove_file(source)?;
        fs::remove_dir(sessions)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
