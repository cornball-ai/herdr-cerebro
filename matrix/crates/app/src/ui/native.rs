//! A private harness conversation viewed through the same composer, Markdown and tool cards as rooms.
use super::*;
mod observer;
pub use observer::{Compose, attached_session, terminal_events};
use crate::hosted::TerminalFactory;
use gpui_kit::component::input::InputEvent;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use twayblade_core::agent_cards::Block;

#[derive(Clone, Deserialize)]
pub struct NativeSession {
    pub id: String,
    pub native_id: String,
    pub title: String,
    pub provider: String,
    pub helper: PathBuf,
    #[serde(default)]
    pub machine: Option<String>,
}

pub(crate) fn valid_alias(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._@".contains(&b))
}

pub(crate) fn helper_command(
    helper: &std::path::Path,
    machine: Option<&str>,
    args: &[&str],
) -> Result<Command, String> {
    if let Some(alias) = machine {
        if !valid_alias(alias)
            || !args
                .iter()
                .all(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return Err("Invalid SSH host or session identifier.".into());
        }
        let mut ssh = Command::new("ssh");
        ssh.args([
            "-T",
            "-oBatchMode=yes",
            "-oConnectTimeout=7",
            "-oStrictHostKeyChecking=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "--",
            alias,
        ]);
        // Remote SSH commands pass through a shell. Only validated protocol words appear here.
        let remote = "p=\"$HOME/.local/libexec/cerebro/cerebelo\"; \
                      if [ ! -x \"$p\" ]; then p=\"$HOME/.local/bin/cerebelo\"; fi; \
                      if [ ! -x \"$p\" ]; then p=cerebelo; fi; exec \"$p\" sessions";
        if args == ["mirror-session"] {
            ssh.arg(r#"exec "$HOME/.local/bin/cerebelo-mirror-session""#);
        } else {
            ssh.arg(format!("{remote} {}", args.join(" ")));
        }
        Ok(ssh)
    } else if args == ["mirror-session"] {
        let home = std::env::var_os("HOME").ok_or("Missing home directory")?;
        Ok(Command::new(std::path::PathBuf::from(home).join(".local/bin/cerebelo-mirror-session")))
    } else {
        let mut local = Command::new(helper);
        local.arg("sessions").args(args);
        Ok(local)
    }
}

fn speaker_name(provider: &str) -> &str {
    match provider {
        "codex" => "Codex",
        "claude" => "Claude",
        "corteza" => "Corteza",
        other => other,
    }
}

impl NativeSession {
    pub fn valid(&self) -> bool {
        self.helper.is_absolute()
            && matches!(self.provider.as_str(), "codex" | "claude" | "corteza")
            && self.machine.as_deref().is_none_or(valid_alias)
            && self.id.len() == 64
            && self.id.bytes().all(|b| b.is_ascii_hexdigit())
            && !self.native_id.is_empty()
            && !self.title.trim().is_empty()
    }

    pub(crate) fn call(&self, args: &[&str], input: Option<&Value>) -> Result<Value, String> {
        let mut child = helper_command(&self.helper, self.machine.as_deref(), args)?
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let write = if let Some(input) = input {
            child
                .stdin
                .take()
                .ok_or("Missing helper input")?
                .write_all(input.to_string().as_bytes())
        } else {
            Ok(())
        };
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        write.map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!("Session helper exited with {}", output.status));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    }

    fn writable(&self) -> bool {
        if self.provider == "corteza" {
            return false;
        }
        self.call(&["scan"], None).ok().is_some_and(|scan| {
            scan["sessions"].as_array().is_some_and(|rows| {
                rows.iter().any(|r| {
                    r["id"] == self.id && r["kind"] == self.provider && r["can_send"] == true
                })
            })
        })
    }
    pub fn chat_key(&self) -> String {
        format!("native/{}/{}", self.machine.as_deref().unwrap_or(""), self.id)
    }

    pub fn terminal_command(&self) -> Result<Vec<String>,String> {
        if !self.valid(){return Err("Invalid session reference.".into());}
        let scan=self.call(&["scan"],None)?;
        let row=scan["sessions"].as_array().and_then(|v|v.iter().find(|r|
            r["id"]==self.id && r["kind"]==self.provider && r["native_id"]==self.native_id
        )).ok_or("The host can no longer find this session.")?;
        if row["managed"]==true || !row["workspace_id"].is_null(){return Err("This worker has no host terminal.".into());}
        let native=&self.native_id;
        let codex=self.provider=="codex" && row["can_send"]==true && row["history_available"]==true
            && native.len()==36 && native.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_hexdigit()});
        if !codex && row["attachable"]!=true {return Err("The host has no terminal for this session.".into());}
        if let Some(host)=&self.machine {
            let remote=if codex {format!("PATH=\"$HOME/.local/bin:$PATH\" exec codex --remote unix:// resume {native}")}
                else {format!("p=\"$HOME/.local/libexec/cerebro/cerebelo\"; test -x \"$p\" || p=\"$HOME/.local/bin/cerebelo\"; exec \"$p\" sessions attach {}", self.id)};
            Ok(["ssh","-tt","-oStrictHostKeyChecking=yes","-oClearAllForwardings=yes","-oForwardAgent=no","--",host,&remote].map(String::from).to_vec())
        } else if codex {
            Ok(["sh","-c","PATH=\"$HOME/.local/bin:$PATH\" exec codex --remote unix:// resume \"$1\"","cerebro",native].map(String::from).to_vec())
        } else {
            Ok(vec![self.helper.to_string_lossy().into_owned(),"sessions".into(),"attach".into(),self.id.clone()])
        }
    }
    fn reply_state(&self) -> String {
        if self.provider == "claude" {
            return self
                .call(&["claude-state", &self.id], None)
                .ok()
                .and_then(|v| v["status"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".into());
        }
        if self.writable() {
            "ready".into()
        } else {
            "history".into()
        }
    }

    pub(crate) fn history(&self) -> Result<Value, String> {
        let page = self.call(&["history", &self.id], None)?;
        if page["status"] != "ok"
            || page["native_id"] != self.native_id
            || !page["messages"].is_array()
        {
            return Err("The host couldn't open this conversation.".into());
        }
        Ok(page)
    }
}

fn messages(rows: &[Value], provider: &str) -> Vec<crate::backend::Message> {
    let mut result: Vec<crate::backend::Message> = Vec::new();
    for row in rows {
        let (Some(id), Some(text)) = (row["entry_id"].as_str(), row["text"].as_str()) else {
            continue;
        };
        let at = (row["at"].as_f64().unwrap_or_default() * 1000.) as i64;
        let speaker = match row["role"].as_str() {
            Some("user") => "You",
            Some("assistant") => speaker_name(provider),
            Some("tool") => {
                let card = Block::Card {
                    tool: true,
                    title: text.to_owned(),
                    status: row["tool"]["status"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    details: row["tool"]["details"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                };
                if let Some(prev) = result
                    .last_mut()
                    .filter(|m| m.body.is_empty() && !m.agent_blocks.is_empty())
                {
                    prev.agent_blocks.push(card);
                } else {
                    result.push(crate::backend::Message {
                        id: id.to_owned(),
                        sender: provider.to_owned(),
                        display_name: speaker_name(provider).into(),
                        timestamp_ms: at,
                        agent_blocks: vec![card],
                        ..Default::default()
                    });
                }
                continue;
            }
            _ => continue,
        };
        result.push(crate::backend::Message {
            id: id.to_owned(),
            display_name: speaker.to_owned(),
            sender: if speaker == "You" {
                "operator"
            } else {
                provider
            }
            .to_owned(),
            timestamp_ms: at,
            rich: twayblade_core::rich_text::incoming_markdown(text).map(std::sync::Arc::new),
            body: text.to_owned(),
            ..Default::default()
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::messages;
    use serde_json::json;

    #[test]
    fn journal_rows_use_the_shared_timeline_without_inventing_matrix_events() {
        let page = json!({"messages":[
            {"entry_id":"one","role":"user","text":"Please check","at":1737203000.0},
            {"entry_id":"two","role":"tool","text":"Read file",
             "tool":{"status":"completed","details":["src/main.rs"]}},
            {"entry_id":"three","role":"tool","text":"List files","tool":{"status":"completed"}},
            {"entry_id":"four","role":"assistant","text":"**Ready**","at":1737203001.0},
            {"entry_id":"hidden","role":"system","text":"outside the timeline"}
        ]});
        let rows = messages(page["messages"].as_array().unwrap(), "codex");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            (&*rows[0].sender, rows[0].timestamp_ms),
            ("operator", 1737203000000)
        );
        assert!(rows[1].body.is_empty());
        assert_eq!(rows[1].agent_blocks.len(), 2);
        assert!(matches!(
            &rows[1].agent_blocks[0],
            super::Block::Card { details, .. } if details == &["src/main.rs"]
        ));
        assert_eq!(
            (&*rows[2].display_name, &*rows[2].body),
            ("Codex", "**Ready**")
        );
        assert!(rows[2].rich.is_some());
        assert!(rows.iter().all(|r| r.event_id.is_none()));
    }
}

pub(crate) struct NativeChat {
    attached: Option<observer::Attached>,
    pub(crate) session: NativeSession,
    terminal: Option<TerminalFactory>,
    pub(crate) pane: Option<(AnyView, FocusHandle)>,
    reading: bool,
    writable: bool,
    reply_state: String,
    check_writer: Instant,
    sending: bool,
    feedback: String,
    read_error: String,
    journal_rows: Value,
    scroll: ScrollHandle,
    _input: Subscription,
}

impl MatrixApp {
    pub(crate) fn initialize_native(
        &mut self,
        session: NativeSession,
        terminal: Option<TerminalFactory>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.subscribe_in(
            &self.composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    this.submit_native(window, cx);
                }
                cx.notify();
            },
        );
        self.snapshot.user_id = "operator".into();
        self.snapshot.selected_room = session.id.clone();
        self.native = Some(NativeChat {
            attached: None,
            session,
            terminal,
            pane: None,
            reading: false,
            writable: false,
            reply_state: String::new(),
            sending: false,
            check_writer: Instant::now(),
            feedback: String::new(),
            read_error: String::new(),
            journal_rows: Value::Null,
            scroll: ScrollHandle::new(),
            _input: input,
        });
    }

    pub(crate) fn attach_composer(&mut self, compose: Compose) {
        if let Some(native) = &mut self.native {
            native.attached = Some(observer::Attached { transcript: Default::default(), compose });
        }
    }

    fn poll_native(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let native = self.native.as_mut().unwrap();
        if native.attached.is_some() || native.reading || native.pane.is_some() {
            return;
        }
        native.reading = true;
        let session = native.session.clone();
        let check = Instant::now() >= native.check_writer;
        if check {
            native.check_writer = Instant::now() + Duration::from_secs(10);
        }
        cx.spawn_in(window, async move |view, cx| {
            let (history, writer) = cx
                .background_spawn(async move {
                    (session.history(), check.then(|| session.reply_state()))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                let native = this.native.as_mut().unwrap();
                if let Some(writer) = writer {
                    native.writable = matches!(writer.as_str(), "ready" | "saved");
                    if native.reply_state != writer && native.writable && !native.sending {
                        native.feedback.clear();
                    }
                    native.reply_state = writer;
                }
                match history {
                    Ok(page) => {
                        let follow =
                            native.scroll.offset().y <= -native.scroll.max_offset().y + px(3.);
                        if native.journal_rows != page["messages"] {
                            this.snapshot.messages = messages(
                                page["messages"].as_array().map(Vec::as_slice).unwrap_or_default(),
                                &native.session.provider,
                            );
                            this.groups = model::grouped(&this.snapshot.messages);
                            native.journal_rows = page["messages"].clone();
                            if follow {
                                native.scroll.scroll_to_bottom();
                            }
                        }
                        native.read_error.clear();
                    }
                    Err(error) => {
                        native.read_error = error;
                        native.writable = false;
                    }
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = view.update(cx, |this, cx| {
                this.native.as_mut().unwrap().reading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_native(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        let native = self.native.as_mut().unwrap();
        if text.trim().is_empty()
            || native.sending
            || !native.writable
            || !native.read_error.is_empty()
        {
            return;
        }
        if let Some(attached) = &native.attached {
            match (attached.compose)(&text, cx) {
                Ok(()) => {
                    native.feedback.clear();
                    self.composer.update(cx, |input, cx| input.set_value("", window, cx));
                }
                Err(reason) => native.feedback = reason,
            }
            cx.notify();
            return;
        }
        native.sending = true;
        let resume = native.reply_state == "saved";
        if resume {
            native.feedback = "Resuming Claude in this conversation…".into();
        }
        let session = native.session.clone();
        let request = json!({ "text": text });
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_spawn(async move {
                    if session.history().is_err() {
                        return Ok(json!({"status":"unavailable"}));
                    }
                    if resume {
                        let resumed = session.call(&["resume-claude", &session.id], None)?;
                        if resumed["status"] != "ready" {
                            return Ok(resumed);
                        }
                    } else if !session.writable() {
                        return Ok(json!({"status":"unavailable"}));
                    }
                    session.call(&["send", &session.id], Some(&request))
                })
                .await;
            let _ = view.update_in(cx, |this, window, cx| {
                let native = this.native.as_mut().unwrap();
                native.sending = false;
                native.check_writer = Instant::now();
                let status = result.as_ref().ok().and_then(|r| r["status"].as_str());
                native.feedback = match status {
                    Some("submitted") => String::new(),
                    Some("queued") => "Queued".into(),
                    Some(
                        "foreground" | "background" | "busy" | "live" | "missing_project"
                        | "missing_cli" | "resume_unconfirmed" | "unsupported",
                    ) => claude_hint(status.unwrap()).to_owned(),
                    Some("unavailable") => {
                        native.writable = false;
                        if native.terminal.is_some() {
                            "Open Terminal to reply.".into()
                        } else {
                            "The host has no writable session for this conversation.".into()
                        }
                    }
                    _ => {
                        "Delivery unconfirmed. Check the conversation before sending again.".into()
                    }
                };
                if matches!(status, Some("submitted" | "queued"))
                    && this.composer.read(cx).value().as_ref() == text
                {
                    this.composer
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn native_conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.poll_native(window, cx);
        let native = self.native.as_ref().unwrap();
        let terminal_open = native.pane.is_some();
        let switch = Button::new("native-switch")
            .ghost()
            .label(if terminal_open { "Chat" } else { "Terminal" })
            .on_click(cx.listener(|this, _, window, cx| {
                let native = this.native.as_mut().unwrap();
                if native.pane.take().is_some() {
                    this.composer.read(cx).focus_handle(cx).focus(window, cx);
                } else if let Some(open) = &native.terminal {
                    let (view, focus) = open(window, cx);
                    native.pane = Some((view, focus.clone()));
                    focus.focus(window, cx);
                }
                cx.notify();
            }));
        let mut view = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .px_3()
                    .gap_2()
                    .justify_between()
                    .child(native.session.title.clone())
                    .when(native.terminal.is_some(), |row| row.child(switch)),
            );
        if let Some((pane, _)) = &native.pane {
            return view
                .child(div().flex_1().min_h_0().child(pane.clone()))
                .into_any_element();
        }
        let mut timeline = v_flex()
            .id("native-history")
            .track_scroll(&native.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_3();
        for index in 0..self.groups.len() {
            timeline = timeline.child(self.message_group(index, cx));
        }
        view = view.child(timeline);
        let notice = if !native.read_error.is_empty() {
            &native.read_error
        } else if !native.feedback.is_empty() {
            &native.feedback
        } else if native.attached.is_some() && !native.writable {
            "Reading the terminal conversation…"
        } else if native.session.provider == "claude"
            && !native.reply_state.is_empty()
            && native.reply_state != "ready"
        {
            claude_hint(&native.reply_state)
        } else if !native.writable && native.terminal.is_some() {
            "Reply in Terminal"
        } else if !native.writable {
            if native.reading && native.journal_rows.is_null() {
                "Opening conversation…"
            } else {
                "History only. This session has no active writer on this machine."
            }
        } else {
            ""
        };
        if !notice.is_empty() {
            view = view.child(h_flex().px_3().child(notice.to_owned()).child(copy_button(
                "copy-native-status",
                "Copy status",
                notice.to_owned().into(),
            )));
        }
        view.child(
            h_flex().key_context("Composer").p_2().child(Textarea::new(&self.composer).text_size(rems(1.))).child(
                super::conversation::send_button(
                    self.composer.read(cx).value().trim().is_empty(),
                    false,
                )
                .disabled(
                    !native.writable || !native.read_error.is_empty()
                        || native.sending
                        || self.composer.read(cx).value().trim().is_empty(),
                )
                .on_click(cx.listener(|this, _, w, cx| this.submit_native(w, cx))),
            ),
        )
        .into_any_element()
    }
}

fn claude_hint(state: &str) -> &'static str {
    match state {
        "saved" => "Send a message to resume this Claude conversation.",
        "foreground" => "Claude is open in a terminal. Run /background there to reply here.",
        "background" | "busy" | "live" => {
            "Claude is running. Finish the current turn or permission prompt in Claude to enable replies here."
        }
        "missing_project" => "Claude’s original working directory is unavailable on this machine.",
        "missing_cli" => {
            "Install Claude Code on the machine that holds this conversation to resume it."
        }
        "unsupported" => {
            "This Claude Code release does not support the preview’s saved-session resume route."
        }
        "resume_unconfirmed" => {
            "Claude did not confirm the original session was ready. Your message was kept as a draft."
        }
        _ => "The host could not confirm how to reply. Check its connection and preview helper.",
    }
}
