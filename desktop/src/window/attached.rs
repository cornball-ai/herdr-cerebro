// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! An alternate view of one already attached Core pane. The log reader never writes
//! to the terminal. Input goes through the original TerminalView's Core channel.
use super::*;
mod rooms;
pub(super) use rooms::RoomLinks;
use agent_chat::{Notification, notifications};
use std::process::{Child, Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    address: String,
    machine: Option<String>,
    generation: u64,
    created: u64,
    pid: u64,
    channel: u32,
    provider: &'static str,
    source: String,
}

fn codex_id(lines: &str) -> Option<String> {
    // Only accept the Codex status field at the start of the footer. A UUID
    // mentioned in a prompt, a tool, a window title or scrollback is unrelated.
    let mut ids = lines.lines().rev().take(3).filter_map(|line| {
        let line = line.trim();
        let id = line.get(..36)?;
        if !id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        }) {
            return None;
        }
        let rest = line[36..].trim_start();
        (rest.starts_with('·') && !rest[2..].trim().is_empty()).then(|| id.to_owned())
    });
    let one = ids.next()?;
    ids.next().is_none().then_some(one)
}

fn agent(record: &Value) -> Option<&str> {
    record["report"]["app"]
        .as_str()
        .or_else(|| record["foreground"]["name"].as_str())
}

impl Target {
    fn read(app: &AppWindow, pane: &str, cx: &App) -> Result<Self, String> {
        let changed = "This terminal is no longer attached.";
        let term = app.terms.get(pane).ok_or(changed)?;
        let record = app.live.get(&term.address).ok_or(changed)?;
        if app.swapped.contains_key(pane)
            || record["state"] != "live"
            || app.model.address_of(pane).as_ref() != Some(&term.address)
        {
            return Err(changed.into());
        }
        let terminal = term.view.read(cx);
        let channel = terminal.compose_channel().ok_or(changed)?;
        let (provider, source) = match agent(record) {
            Some("codex") => {
                let total = terminal.text_rows(0, 0).total;
                let rows = terminal.text_rows(total.saturating_sub(3), 3);
                let lines = rows
                    .rows
                    .iter()
                    .map(|r| {
                        r.cells
                            .iter()
                            .map(|c| {
                                if c.text.is_empty() {
                                    " "
                                } else {
                                    c.text.as_str()
                                }
                            })
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    "codex",
                    codex_id(&lines).ok_or(
                        "Show Thread ID first in Codex /statusline, then open Chat again.",
                    )?,
                )
            }
            Some("claude" | "claude-code") => {
                let pid = record["foreground"]["pid"]
                    .as_u64()
                    .or_else(|| record["pid"].as_u64())
                    .ok_or("Claude hasn't reported its foreground process yet.")?;
                ("claude", pid.to_string())
            }
            _ => return Err("Chat needs a running Codex or Claude session in this pane.".into()),
        };
        Ok(Self {
            address: term.address.clone(),
            machine: term
                .address
                .split_once('/')
                .map(|(name, _)| name.to_owned()),
            generation: app.core_generation,
            created: record["created_ms"].as_u64().ok_or(changed)?,
            pid: record["pid"].as_u64().ok_or(changed)?,
            channel,
            provider,
            source,
        })
    }

    fn observe(&self) -> Result<Child, String> {
        let mut cmd = if let Some(host) = &self.machine {
            if !host
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.@".contains(&c))
            {
                return Err("Chat needs an SSH host alias for this machine.".into());
            }
            let mut cmd = Command::new("ssh");
            cmd.args([
                "-T",
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oForwardAgent=no",
                "-oClearAllForwardings=yes",
                "-oConnectTimeout=7",
                "--",
                host,
            ]);
            // Only validated UUIDs and decimal process IDs can reach this command.
            cmd.arg(format!(
                "p=\"$HOME/.local/bin/chat-observer\"; \
                if [ ! -x \"$p\" ]; then p=chat-observer; fi; exec \"$p\" {} {}",
                self.provider, self.source
            ));
            cmd
        } else {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut cmd = Command::new(exe.with_file_name("chat-observer"));
            cmd.args([self.provider, &self.source]);
            cmd
        };
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Couldn’t start the transcript reader. {e}"))
    }
}

pub(super) struct Attached {
    target: Target,
    pub(super) view: AnyView,
    pub(super) visible: bool,
    child: Child,
    _updates: Task<()>,
}

impl Drop for Attached {
    fn drop(&mut self) {
        // EOF stops a remote reader as well. The local process also needs to be reaped.
        self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl AppWindow {
    pub(super) fn has_agent_bar(&self, pane: &str) -> bool {
        // A visible conversation needs a way back even after the agent exits.
        self.live_agent(pane) || self.pane_content(pane).is_some()
    }

    pub(super) fn pane_chat(&self, pane: &str) -> Option<&AnyView> {
        self.attached
            .get(pane)
            .filter(|a| a.visible)
            .map(|a| &a.view)
    }

    pub(super) fn toggle_chat(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible_script(pane).is_some() || self.room_links.showing.as_deref() == Some(pane) {
            self.switch_pane_view(pane, cerebro_matrix::PaneView::Terminal, window, cx);
            return;
        }
        self.model.focus_pane(pane);
        self.focused_pane = Some(pane.to_owned());
        self.synced_model_pane = self.model.focused_pane();
        let result = if let Some(a) = self.attached.get_mut(pane).filter(|a| a.visible) {
            a.visible = false;
            Ok(())
        } else {
            self.attach_chat(pane, window, cx)
        };
        if let Err(error) = result {
            if !self.live_agent(pane) && self.focus_room_from_shell(pane, window, cx)
            {
                return;
            }
            if let Some(chats) = &self.chats
                && let Some(address) = self.model.address_of(pane)
                && let Some(key) = chats.links.chat(pane, &address)
                && let Some(sidebar) = chats.sidebar.clone()
                && !matches!(
                    self.live.get(&address).and_then(agent),
                    Some("codex" | "claude" | "claude-code")
                )
                && let Some(target) = sidebar.update(cx, |s, cx| s.host_chat(&key, window, cx))
            {
                self.reveal_conversation_tab(target, window, cx);
                return;
            }
            self.chat_hint = Some((pane.to_owned(), error));
        } else {
            self.chat_hint = None;
            self.read_attached_chat(pane, window, cx);
        }
        if let Some(focus) = self.pane_focus(pane, cx) {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn attach_chat(
        &mut self,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = Target::read(self, pane, cx)?;
        if let Some(a) = self.attached.get_mut(pane)
            && a.target == target
            && a.child.try_wait().is_ok_and(|s| s.is_none())
        {
            a.visible = true;
            return Ok(());
        }
        let mut child = target.observe()?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Couldn’t open the transcript stream.")?;
        let (tx, rx) = async_channel::bounded::<Notification>(128);
        let expected = (target.provider == "codex").then(|| target.source.clone());
        std::thread::spawn(move || {
            for note in notifications(stdout, expected) {
                if tx.send_blocking(note).is_err() {
                    break;
                }
            }
        });
        let owner = cx.weak_entity();
        let pane_id = pane.to_owned();
        let saved = target.clone();
        let compose = std::rc::Rc::new(move |text: &str, cx: &mut App| -> Result<(), String> {
            let Some(app) = owner.upgrade() else {
                return Err("Terminal closed.".into());
            };
            app.update(cx, |app, cx| {
                let pane = pane_id.as_str();
                if app.model.focused_pane().as_deref() != Some(pane)
                    || app.pane_mode(pane) != cerebro_matrix::PaneView::Chat
                    || Target::read(app, pane, cx).as_ref() != Ok(&saved)
                    || !app
                        .attached
                        .get_mut(pane)
                        .is_some_and(|a| a.child.try_wait().is_ok_and(|s| s.is_none()))
                {
                    return Err("The terminal changed. Check Terminal before sending.".into());
                }
                let record = app
                    .live
                    .get(&saved.address)
                    .ok_or("Terminal disconnected.")?;
                match record["status"].as_str() {
                    Some("idle" | "done" | "working") => {}
                    Some("blocked") => {
                        return Err("Open Terminal to answer the pending request.".into());
                    }
                    _ => return Err("Check the running agent in Terminal before sending.".into()),
                }
                let term = app.terms.get(pane).ok_or("Terminal closed.")?;
                term.view.read(cx).compose_message(text, saved.channel)
            })
        });
        let view = cerebro_matrix::attached_chat(
            target.provider.into(),
            pane.to_owned(),
            String::new(),
            compose,
            window,
            cx,
        );
        let content = view.clone();
        let updates = cx.spawn(async move |owner, cx| {
            let mut identified = false;
            while let Ok(first) = rx.recv().await {
                let mut batch = vec![first];
                while batch.len() < 128
                    && let Ok(next) = rx.try_recv()
                {
                    batch.push(next);
                }
                cx.update(|cx| cerebro_matrix::terminal_events(&content, &batch, false, cx));
                if !identified && cx.update(|cx| cerebro_matrix::attached_session(&content,cx).is_some()) {
                    identified = true;
                    let _ = owner.update(cx, |_, cx| cx.notify());
                }
            }
            cx.update(|cx| cerebro_matrix::terminal_events(&content, &[], true, cx));
        });
        self.attached.insert(
            pane.to_owned(),
            Attached {
                target,
                view,
                visible: true,
                child,
                _updates: updates,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{agent, codex_id};

    #[test]
    fn core_reports_activity_separately_from_the_conversation() {
        let row = serde_json::json!({
            "status": "working",
            "report": {"state":"working", "app":"codex", "id":"worker/7"}
        });
        assert_eq!(agent(&row), Some("codex"));
        assert_eq!(codex_id(row["report"]["id"].as_str().unwrap()), None);
    }
    #[test]
    fn status_line_not_a_prompt_or_ambiguous_id() {
        let a = "01234567-89ab-7def-0123-456789abcdef";
        let b = "01234567-89ab-7def-0123-456789abcded";
        assert_eq!(
            codex_id(&format!("  {a} · model · folder\n  75%")),
            Some(a.into())
        );
        assert!(codex_id(&format!("› open {a} · model")).is_none());
        assert!(codex_id(&format!("{a} · model\n{b} · model")).is_none());
        assert!(codex_id(&format!("{a} · model\n1\n2\n3")).is_none());
    }
}
