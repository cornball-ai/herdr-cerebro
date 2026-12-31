// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Read one live journal and emit only ACP session/update notifications.
//! No prompt, agent startup, terminal input or Matrix credentials here.
use agent_chat::boundaries::{RECORD, agent_home, claude_path, codex_path, point, uuid};
use agent_chat::journal::updates;
use anyhow::{Context, Result, bail, ensure};
use notify::{RecursiveMode, Watcher};
use serde_json::{Value as V, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::mpsc,
};

#[path = "chat-observer/page.rs"]
mod page;

const TAIL: u64 = 12 * 1024 * 1024;
fn registry(path: &Path, pid: u32) -> Result<String> {
    ensure!(fs::symlink_metadata(path)?.is_file());
    let raw = fs::File::open(path)?.take(128 * 1024);
    let record: V = serde_json::from_reader(raw)?;
    ensure!(record["pid"] == pid);
    let id = record["sessionId"]
        .as_str()
        .context("missing Claude session")?;
    ensure!(uuid(id));
    Ok(id.into())
}

fn write_update(w: &mut impl Write, id: &str, update: V) -> Result<()> {
    serde_json::to_writer(
        &mut *w,
        &json!({
            "jsonrpc":"2.0", "method":"session/update","params":{"sessionId":id,"update":update}
        }),
    )?;
    w.write_all(b"\n")?;
    Ok(())
}

struct Tail {
    input: BufReader<fs::File>,
    pending: Vec<u8>,
    skip: bool,
}

impl Tail {
    fn new(mut file: fs::File) -> Result<Self> {
        let start = file.metadata()?.len().saturating_sub(TAIL);
        file.seek(SeekFrom::Start(start))?;
        Ok(Self {
            input: BufReader::new(file),
            pending: vec![],
            skip: start > 0,
        })
    }

    fn drain(&mut self, provider: &str, id: &str, w: &mut impl Write) -> Result<()> {
        ensure!(
            self.input.get_ref().metadata()?.len() >= self.input.stream_position()?,
            "transcript truncated"
        );
        loop {
            let bytes = self.input.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            let end = bytes.iter().position(|c| *c == b'\n');
            let n = end.unwrap_or(bytes.len());
            if self.pending.len() + n > RECORD as usize {
                self.skip = true;
            }
            if !self.skip {
                self.pending.extend_from_slice(&bytes[..n]);
            }
            self.input.consume(n + usize::from(end.is_some()));
            if end.is_some() {
                if !self.skip
                    && let Ok(v) = serde_json::from_slice::<V>(&self.pending)
                {
                    for mut event in updates(&v, provider, id) {
                        event["_meta"] = json!({"ai.cornball/timestamp":v["timestamp"]});
                        if matches!(
                            event["sessionUpdate"].as_str(),
                            Some("user_message_chunk" | "agent_message_chunk")
                        ) {
                            event["_meta"]["ai.cornball/point"] =
                                point(self.input.stream_position()?, &self.pending).into();
                        }
                        write_update(w, id, event)?;
                    }
                }
                self.pending.clear();
                self.skip = false;
            }
        }
        w.flush()?;
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn replaced(event: &notify::Event, file: &Path) -> bool {
    use notify::{EventKind, event::ModifyKind};
    event.need_rescan()
        || (matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
        ) && event.paths.iter().any(|p| p == file))
}

fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("--version") {
        println!("chat-observer {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = env::args().skip(1);
    let provider = args.next().context("missing provider")?;
    let target = args.next().context("missing session")?;
    let cursor = match args.next().as_deref() {
        None => None,
        Some("--page") => Some(args.next().context("missing page cursor")?),
        _ => bail!("unknown observer mode"),
    };
    ensure!(args.next().is_none());
    let root = agent_home(&provider)?;
    let mut marker = None;
    let (id, file) = match provider.as_str() {
        "codex" => {
            let file = codex_path(&root, &target)?;
            (target, file)
        }
        "claude" => {
            let pid = target.parse::<u32>()?;
            let path = root.join("sessions").join(format!("{pid}.json"));
            let id = registry(&path, pid)?;
            let file = claude_path(&root, &id)?;
            marker = Some((path, pid));
            (id, file)
        }
        _ => bail!("unsupported provider"),
    };
    if let Some(cursor) = cursor {
        let mut output = Vec::new();
        page::snapshot(fs::File::open(&file)?, &provider, &id, &cursor, &mut output)?;
        if let Some((path, pid)) = marker {
            ensure!(registry(&path, pid)? == id, "Claude session changed");
        }
        io::stdout().lock().write_all(&output)?;
        return Ok(());
    }
    // Install watches before reading. Coalesced events need only one catch-up.
    let (tx, rx) = mpsc::sync_channel(1);
    let events = tx.clone();
    #[cfg(windows)]
    let invalid = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(windows)]
    let (changed, watched) = (invalid.clone(), file.clone());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        #[cfg(windows)]
        if event.as_ref().map_or(true, |ev| replaced(ev, &watched)) {
            changed.store(true, std::sync::atomic::Ordering::Release);
            let _ = events.try_send(());
            return;
        }
        if event.is_err() || event.is_ok_and(|ev| !ev.kind.is_access()) {
            let _ = events.try_send(());
        }
    })?;
    watcher.watch(&file, RecursiveMode::NonRecursive)?;
    if let Some((path, _)) = &marker {
        watcher.watch(
            path.parent().context("no registry")?,
            RecursiveMode::NonRecursive,
        )?;
    }
    let mut tail = Tail::new(fs::File::open(&file)?)?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    // The pipe is a lifetime handle only. No commands are accepted on stdin.
    let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed = ended.clone();
    std::thread::spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        closed.store(true, std::sync::atomic::Ordering::Release);
        let _ = tx.try_send(());
    });
    let mut initial = true;
    loop {
        if let Some((path, pid)) = &marker {
            ensure!(registry(path, *pid)? == id, "Claude session changed");
        }
        let current = fs::symlink_metadata(&file)?;
        let original = tail.input.get_ref().metadata()?;
        ensure!(current.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!((current.dev(), current.ino()) == (original.dev(), original.ino()));
        }
        #[cfg(windows)]
        {
            // Creation time is a secondary check. Replacements can inherit
            // the timestamp, so stop on rename and removal events as well.
            ensure!(current.created()? == original.created()?);
            ensure!(
                !invalid.load(std::sync::atomic::Ordering::Acquire),
                "Journal replaced"
            );
        }
        tail.drain(&provider, &id, &mut output)?;
        if initial {
            write_update(
                &mut output,
                &id,
                json!({"sessionUpdate":"session_info_update",
                "_meta":{"ai.cornball/ready":true}}),
            )?;
            output.flush()?;
            initial = false;
        }
        if rx.recv().is_err() || ended.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_on_journal_replacement_but_keep_append_notifications() {
        use notify::{
            Event, EventKind,
            event::{DataChange, ModifyKind, RemoveKind, RenameMode},
        };
        let path = Path::new("session.jsonl");
        let event = |kind| Event::new(kind).add_path(path.to_owned());
        let moved = event(EventKind::Modify(ModifyKind::Name(RenameMode::Both)));
        assert!(replaced(&moved, path));
        assert!(replaced(&event(EventKind::Remove(RemoveKind::File)), path));
        assert!(!replaced(&moved, Path::new("another.jsonl")));
        assert!(!replaced(
            &event(EventKind::Modify(ModifyKind::Data(DataChange::Size))),
            path
        ));
    }

    #[test]
    fn queued_prompts_are_visible_but_summaries_and_notifications_are_not() {
        let mut row = json!({"sessionId":"s", "type":"attachment",
            "attachment":{"type":"queued_command","commandMode":"prompt","prompt":"Keep going"}});
        let events = updates(&row, "claude", "s");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["sessionUpdate"], "user_message_chunk");
        assert_eq!(events[0]["content"]["text"], "Keep going");
        assert!(updates(&row, "claude", "other").is_empty());
        let a = &mut row["attachment"];
        a["origin"] = json!({"kind":"human"});
        assert_eq!(updates(&row, "claude", "s").len(), 1);
        row["attachment"]["isMeta"] = true.into();
        assert!(updates(&row, "claude", "s").is_empty());
        row["attachment"]["origin"] = json!({"kind":"peer"});
        row["attachment"]["prompt"] = "[Subagent hand-back] Done".into();
        assert!(updates(&row, "claude", "s").is_empty());
        row["attachment"]["isMeta"] = false.into();
        row["attachment"]["prompt"] = "Done".into();
        assert!(updates(&row, "claude", "s").is_empty());
        row["attachment"]["origin"] = json!({"kind":"human"});
        row["attachment"]["commandMode"] = "task-notification".into();
        assert!(updates(&row, "claude", "s").is_empty());
        for flag in [
            "isCompactSummary",
            "isVisibleInTranscriptOnly",
            "isMeta",
            "isSidechain",
        ] {
            let hidden = json!({"sessionId":"s","type":"user",(flag):true,
                "message":{"role":"user","content":"Hidden context"}});
            assert!(updates(&hidden, "claude", "s").is_empty(), "{flag}");
        }
    }

    #[test]
    fn observer_admits_only_the_matching_claude_session() {
        let mut row = json!({"type":"assistant","sessionId":"one",
            "message":{"role":"assistant","content":[{"type":"text","text":"Rendered once."},
            {"type":"thinking","thinking":"internal"},
            {"type":"tool_use","id":"42","name":"Read","input":{"file_path":"lib.rs"}}]}});
        assert!(updates(&row, "claude", "two").is_empty());
        let out = updates(&row, "claude", "one");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["content"]["text"], "Rendered once.");
        assert_eq!(out[1]["sessionUpdate"], "tool_call");
        assert_eq!(out[1]["title"], "Read · lib.rs");
        row["isSidechain"] = V::Bool(true);
        assert!(updates(&row, "claude", "one").is_empty());
    }

    #[test]
    fn command_detail_survives_updates_without_copying_raw_tool_data() {
        let mut transcript = agent_chat::Transcript::default();
        let command = "cd src\nprintf '%s' 'one two'";
        let input = json!({"cmd":command,"workdir":"/project","env":{"TOKEN":"private"}});
        for record in [
            json!({"type":"function_call","call_id":"c","name":"exec_command","arguments":input.to_string()}),
            json!({"type":"function_call_output","call_id":"c","output":"Exit code: 0\nprivate"}),
        ] {
            let row = json!({"type":"response_item","payload":record});
            let update = updates(&row, "codex", "session").pop().unwrap();
            let mut bytes = vec![];
            write_update(&mut bytes, "session", update).unwrap();
            let note = agent_chat::notifications(bytes.as_slice(), None)
                .next()
                .unwrap();
            transcript.accept(&note).unwrap();
        }
        assert_eq!(transcript.rows().len(), 1);
        let row = &transcript.rows()[0];
        assert_eq!(row["tool"]["status"], "completed");
        assert_eq!(
            row["tool"]["details"],
            json!(["Directory: /project", command])
        );
        assert!(!row.to_string().contains("private"));
    }

    #[test]
    fn observer_codex_ignores_mirrors_and_separates_commands() {
        let mut row = json!({"type":"response_item","payload":{"type":"message","role":"user",
            "content":[{"type":"input_text","text":"first\nsecond"}]}});
        assert_eq!(
            updates(&row, "codex", "one")[0]["content"]["text"],
            "first\nsecond"
        );
        row["type"] = "event_msg".into();
        assert!(updates(&row, "codex", "one").is_empty());
        row["type"] = "response_item".into();
        row["payload"] = json!({"type":"function_call","call_id":"c","name":"exec",
            "arguments":"{\"cmd\":\"ls ./src\"}"});
        let calls = updates(&row, "codex", "one");
        assert_eq!(calls[0]["title"], "exec · ls ./src");
        row["payload"] =
            json!({"type":"function_call_output","call_id":"c","output":"Exit code: 1\nprivate"});
        let end = updates(&row, "codex", "one");
        assert_eq!(end[0]["toolCallId"], calls[0]["toolCallId"]);
        assert_eq!(end[0]["status"], "failed");
        assert!(!end[0].to_string().contains("private"));
    }

    #[test]
    fn observer_preserves_incomplete_rows_and_stops_on_truncation() -> Result<()> {
        let dir = env::temp_dir().join(format!("attached-observer-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("fixture");
        let mut writer = fs::File::create_new(&path)?;
        let mut tail = Tail::new(fs::File::open(&path)?)?;
        let row = json!({"type":"assistant","sessionId":"one",
            "message":{"role":"assistant","content":"read once"}})
        .to_string();
        let mut output = vec![];
        writer.write_all(&row.as_bytes()[..7])?;
        tail.drain("claude", "one", &mut output)?;
        assert!(output.is_empty());
        writeln!(writer, "{}", &row[7..])?;
        tail.drain("claude", "one", &mut output)?;
        tail.drain("claude", "one", &mut output)?;
        let event: V = serde_json::from_slice(&output)?;
        assert_eq!(event["params"]["sessionId"], "one");
        assert_eq!(event["method"], "session/update");
        writer.set_len(0)?;
        assert!(tail.drain("claude", "one", &mut output).is_err());
        drop(tail);
        drop(writer);
        fs::remove_file(&path)?;
        fs::remove_dir(&dir)?;
        Ok(())
    }
}
