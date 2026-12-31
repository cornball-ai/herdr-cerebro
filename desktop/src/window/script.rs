// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! An editor above an existing console. Source text never comes from the PTY.
use super::*;
use gpui_base::input::{Editor, EditorState, Enter, Input, InputEvent, InputState};
use std::ops::Range;

mod files;

// When SSH runs inside a shell, Core can see ssh but not its remote child.
// The operator runs this in R. Never send a probe to an unknown terminal.
const R_SETUP: &str =
    r#"options(prompt=sprintf("R[%d]> ",Sys.getpid()),continue=sprintf("R[%d]+ ",Sys.getpid()))"#;

fn remote_pid(prompt: &str) -> Option<u32> {
    let prefix = prompt
        .strip_suffix(['>', '+'])?
        .strip_prefix("R[")?
        .strip_suffix(']')?;
    let pid = prefix.parse::<u32>().ok()?;
    (pid != 0 && pid.to_string() == prefix).then_some(pid)
}

pub(super) struct Script {
    pub(super) source: String,
    pub(super) editor: Entity<EditorState>,
    visible: bool,
    target: Option<Console>,
    waiting: Option<LowerPane>,
    busy: bool,
    dirty: bool,
    note: String,
    path: Entity<InputState>,
    saved: Option<(PathBuf, String)>,
    file_mode: Option<bool>,
}

#[derive(Clone, PartialEq)]
struct LowerPane {
    pane: String,
    address: String,
    channel: u32,
    generation: u64,
    created: u64,
}

#[derive(Clone, PartialEq)]
struct Console {
    lower: LowerPane,
    pid: u64,
    remote: Option<u32>,
}

impl Console {
    fn matches_process(&self, record: &Value) -> bool {
        let name = if self.remote.is_some() { "ssh" } else { "R" };
        process(record, name) == Some((self.lower.created, self.pid))
    }

    fn ready(&self, view: &TerminalView) -> bool {
        let Some(prompt) = view.console_prompt() else {
            return false;
        };
        match self.remote {
            Some(pid) => remote_pid(&prompt) == Some(pid),
            None => matches!(prompt.as_str(), ">" | "+"),
        }
    }
}

// Direct siblings in this column only. A left pane spanning both rows and a
// second R console in another column must never become implicit destinations.
fn below<'a>(root: &'a Node, from: &str) -> Option<&'a Node> {
    if let Kind::Column { children } = &root.kind
        && let Some(pair) = children.windows(2).find(|pair| pair[0].id == from)
    {
        return pair[1].terminal().map(|_| &pair[1]);
    }
    root.children().iter().find_map(|child| below(child, from))
}

fn process(record: &Value, name: &str) -> Option<(u64, u64)> {
    let fg = &record["foreground"];
    if record["state"] != "live" || fg["name"] != name {
        return None;
    }
    Some((record["created_ms"].as_u64()?, fg["pid"].as_u64()?))
}

// GPUI gives UTF-8 byte offsets. Keep selected code intact for reruns.
// With a caret, advance to the start of the next line only after dispatch.
fn source(text: &str, selection: Range<usize>) -> (&str, Option<usize>) {
    if !selection.is_empty() {
        return (&text[selection], None);
    }
    let at = selection.start;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (
        text[start..end].trim_end_matches('\r'),
        (end < text.len()).then_some(end + 1),
    )
}

impl AppWindow {
    fn below_script(&self, pane: &str) -> Option<&Node> {
        let tab = self.model.active_tab()?;
        let below = below(tab.shown(), pane)?;
        (!self.swapped.contains_key(&below.id) && !self.swapped.contains_key(pane)).then_some(below)
    }

    fn lower_pane(&self, pane: &str, cx: &App) -> Option<LowerPane> {
        let lower = self.below_script(pane)?;
        let term = self.terms.get(&lower.id)?;
        if lower.terminal()? != term.address
            || self.pane_content(&lower.id).is_some()
            || self.visible_script(&lower.id).is_some()
        {
            return None;
        }
        let record = self.live.get(&term.address)?;
        Some(LowerPane {
            pane: lower.id.clone(),
            address: term.address.clone(),
            channel: term.view.read(cx).compose_channel()?,
            generation: self.core_generation,
            created: record["created_ms"].as_u64()?,
        })
    }

    fn console(&self, pane: &str, cx: &App) -> Option<Console> {
        let lower = self.lower_pane(pane, cx)?;
        let record = self.live.get(&lower.address)?;
        let (pid, remote) = if let Some((_, pid)) = process(record, "R") {
            (pid, None)
        } else {
            let (_, pid) = process(record, "ssh")?;
            let prompt = self
                .terms
                .get(&lower.pane)?
                .view
                .read(cx)
                .console_prompt()?;
            (pid, Some(remote_pid(&prompt)?))
        };
        Some(Console { lower, pid, remote })
    }

    pub(super) fn script_switch(&self, pane: &str) -> Option<bool> {
        if self.swapped.contains_key(pane) || !self.terms.contains_key(pane) {
            return None;
        }
        if let Some(s) = self.scripts.get(pane) {
            return Some(s.visible);
        }
        self.below_script(pane).map(|_| false)
    }

    pub(super) fn script_button(
        &self,
        pane: &str,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pane = pane.to_owned();
        div()
            .id("script-toggle")
            .flex_none()
            .mr_1()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .text_color(c("accent"))
            .hover(|el| el.bg(c("hover")))
            .child(if editing { "Close script" } else { "Script" })
            .on_click(cx.listener(move |app, _, w, cx| app.toggle_script(&pane, w, cx)))
            .into_any_element()
    }

    pub(super) fn toggle_script(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) {
        match self.script_switch(pane) {
            Some(true) => self.switch_pane_view(pane, cerebro_matrix::PaneView::Terminal, w, cx),
            Some(false) => self.open_script(pane, w, cx),
            None => {}
        }
    }

    pub(super) fn visible_script(&self, pane: &str) -> Option<&Script> {
        self.scripts
            .get(pane)
            .filter(|s| s.visible && !self.swapped.contains_key(pane))
    }

    pub(super) fn close_focused_script(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.model.focused_pane() else {
            return false;
        };
        self.close_script_view(&pane, w, cx)
    }

    fn close_script_view(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.visible_script(pane).is_none() {
            return false;
        }
        self.switch_pane_view(pane, cerebro_matrix::PaneView::Terminal, w, cx);
        true
    }

    pub(super) fn close_script_action(
        &mut self,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match name {
            "pane.close" => match args["pane"].as_str() {
                Some(id) => self.close_script_view(id, w, cx),
                None => self.close_focused_script(w, cx),
            },
            "tab.close"
                if args["id"]
                    .as_str()
                    .is_none_or(|id| self.model.active_tab().is_some_and(|t| t.id == id)) =>
            {
                self.close_focused_script(w, cx)
            }
            _ => false,
        }
    }

    pub(super) fn hide_script(&mut self, pane: &str) {
        if let Some(s) = self.scripts.get_mut(pane) {
            s.visible = false;
            s.file_mode = None;
        }
    }

    pub(super) fn open_script(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.model.address_of(pane) else {
            return;
        };
        let target = self.console(pane, cx);
        let waiting = if target.is_none() {
            self.lower_pane(pane, cx)
        } else {
            None
        };
        self.switch_pane_view(pane, cerebro_matrix::PaneView::Terminal, w, cx);
        let s = self.scripts.entry(pane.into()).or_insert_with(|| {
            let editor = cx.new(|cx| EditorState::new(w, cx).language("r").line_number(true));
            let id = pane.to_owned();
            cx.subscribe(&editor, move |app, editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(s) = app.scripts.get_mut(&id).filter(|s| s.editor == editor)
                {
                    if !s.dirty || !s.note.is_empty() {
                        s.dirty = true;
                        s.note.clear();
                        cx.notify();
                    }
                }
            })
            .detach();
            Script {
                source,
                target: None,
                waiting: None,
                visible: false,
                busy: false,
                dirty: false,
                editor,
                path: cx.new(|cx| InputState::new(w, cx).placeholder("Local file · ~/script.R")),
                saved: None,
                file_mode: None,
                note: String::new(),
            }
        });
        s.editor.update(cx, |editor, _| {
            editor.set_editor_style(crate::terminal::pane_input_style())
        });
        s.path.update(cx, |path, _| {
            path.set_editor_style(crate::terminal::pane_input_style())
        });
        s.visible = true;
        s.target = target;
        s.waiting = waiting;
        s.note.clear();
        s.editor.focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    fn run_script(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) {
        let target = self.console(pane, cx);
        let Some(s) = self.scripts.get_mut(pane).filter(|s| s.visible && !s.busy) else {
            return;
        };
        s.editor.focus_handle(cx).focus(w, cx);
        cx.notify();
        // The editor may open before R starts or before its SSH prompt is marked.
        // Allow the first run only in the original lower terminal. A replacement R
        // still requires a fresh, explicit attachment.
        if let Some(candidate) = &target
            && s.waiting.as_ref() == Some(&candidate.lower)
        {
            s.target = Some(candidate.clone());
            s.waiting = None;
        }
        let Some(target) = target.filter(|target| Some(target) == s.target.as_ref()) else {
            s.note = if let Some(pid) = s.target.as_ref().and_then(|t| t.remote) {
                format!("Wait for R[{pid}] or reconnect.")
            } else {
                "Check R below and reconnect.".into()
            };
            return;
        };
        let state = s.editor.read(cx);
        let text = state.value();
        let selection = state.selected_range();
        let (snippet, next) = source(&text, selection.clone());
        s.note.clear();
        if snippet.trim().is_empty() {
            if let Some(i) = next {
                s.editor.update(cx, |e, cx| e.set_selected_range(i..i, cx));
            }
            return;
        }
        let code = snippet.to_owned();
        let pane = pane.to_owned();
        let editor = s.editor.clone();
        s.busy = true;
        let core = self.core.clone();
        let params = json!({"terminal": target.lower.address});
        // The live program list may lag a shell exit. Confirm with Core and
        // check the pane and the attachment again when the reply arrives.
        let job = cx.background_executor().spawn(async move {
            core.call_timeout("terminal.get", params, Duration::from_secs(3))
        });
        cx.spawn(async move |this, cx| {
            let live = job.await.ok();
            let _ = this.update(cx, |app, cx| {
                let same = app.console(&pane, cx).as_ref() == Some(&target)
                    && live
                        .as_ref()
                        .is_some_and(|record| target.matches_process(record));
                let Some(s) = app.scripts.get_mut(&pane).filter(|s| s.editor == editor) else {
                    return;
                };
                s.busy = false;
                cx.notify();
                if !same || !s.visible || s.target.as_ref() != Some(&target) {
                    s.note = "R connection changed. Check R below and reconnect.".into();
                    return;
                }
                let state = s.editor.read(cx);
                if state.selected_range() != selection || state.value() != text {
                    s.note = "The script changed before it ran. Press Ctrl+Enter again.".into();
                    return;
                }
                let console = app.terms[&target.lower.pane].view.read(cx);
                if !target.ready(console) {
                    s.note = "Wait for an empty > or + prompt in R below.".into();
                } else if let Err(error) = console.compose_message(&code, target.lower.channel) {
                    s.note = error;
                } else if let Some(i) = next {
                    s.editor.update(cx, |e, cx| e.set_selected_range(i..i, cx));
                }
            });
        })
        .detach();
    }

    pub(super) fn script_view(&self, pane: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self.visible_script(pane)?;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|e| e.bg(c("hover")))
                .child(label)
        };
        let run = pane.to_owned();
        let key = pane.to_owned();
        let shortcut = pane.to_owned();
        let current = self.console(pane, cx);
        let connected = current
            .as_ref()
            .filter(|t| Some(*t) == s.target.as_ref() || Some(&t.lower) == s.waiting.as_ref());
        let ssh = self
            .below_script(pane)
            .and_then(Node::terminal)
            .and_then(|address| self.live.get(address))
            .and_then(|record| process(record, "ssh"))
            .is_some();
        let note = if !s.note.is_empty() {
            s.note.clone()
        } else if let Some(target) = connected {
            format!("R ↓ {}", target.lower.address)
        } else if current.is_some() {
            "Connect to R below.".into()
        } else if ssh {
            if let Some(pid) = s.target.as_ref().and_then(|t| t.remote) {
                format!("Waiting for R[{pid}] below.")
            } else {
                "Paste into R below and press Enter.".into()
            }
        } else {
            "Start R below, then use Ctrl+Enter.".into()
        };
        let connect = pane.to_owned();
        let copy = pane.to_owned();
        let footer = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(c("muted"))
            .when(ssh && current.is_none(), |row| {
                row.child(
                    button("copy-setup", "Copy R setup")
                        .flex_none()
                        .text_color(c("accent"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(R_SETUP.into()));
                            if let Some(s) = app.scripts.get_mut(&copy) {
                                s.note = "Paste in R below, then run with Ctrl+Enter.".into();
                                cx.notify();
                            }
                        })),
                )
            })
            .child(div().flex_1().min_w_0().child(note))
            .when(s.dirty, |row| row.child("Unsaved"))
            .when(connected.is_some(), |row| {
                row.child(
                    button("run-script", "Run ↓  Ctrl+Enter")
                        .flex_none()
                        .text_color(c("accent"))
                        .on_click(cx.listener(move |a, _, w, cx| a.run_script(&run, w, cx))),
                )
            })
            .when(connected.is_none(), |row| {
                row.child(
                    button("connect-script", "Connect")
                        .flex_none()
                        .text_color(c("accent"))
                        .on_click(cx.listener(move |a, _, w, cx| a.open_script(&connect, w, cx))),
                )
            });
        let open_key = pane.to_owned();
        let toolbar = s.file_mode.map(|save| {
            let path = pane.to_owned();
            let submit = pane.to_owned();
            let cancel = pane.to_owned();
            div()
                .key_context("ScriptPath")
                .on_action(cx.listener(move |a, _: &CancelPath, w, cx| a.hide_path(&cancel, w, cx)))
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(c("border"))
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(28.))
                        .px_1()
                        .bg(c("input"))
                        .rounded_md()
                        .capture_action(cx.listener(move |a, _: &Enter, w, cx| {
                            cx.stop_propagation();
                            a.script_file(&path, save, w, cx);
                        }))
                        .child(Input::new(&s.path)),
                )
                .child(
                    button(
                        "local-script",
                        if save {
                            "Save locally"
                        } else {
                            "Load local file"
                        },
                    )
                    .on_click(cx.listener(move |a, _, w, cx| a.script_file(&submit, save, w, cx))),
                )
        });
        let editor = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .font_family(settings::terminal_font())
            .capture_action(cx.listener(move |a, event: &Enter, w, cx| {
                if event.secondary {
                    cx.stop_propagation();
                    a.run_script(&key, w, cx);
                }
            }))
            .child(Editor::new(&s.editor));
        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .bg(c("background"))
                .text_color(c("foreground"))
                .key_context("ScriptPad")
                .on_action(cx.listener(move |a, _: &OpenScript, w, cx| {
                    a.script_path(&open_key, false, w, cx)
                }))
                .on_action(cx.listener(move |a, _: &SaveScript, w, cx| {
                    a.script_path(&shortcut, true, w, cx)
                }))
                .children(toolbar)
                .child(editor)
                .child(footer)
                .into_any_element(),
        )
    }
}

gpui::actions!(script, [SaveScript, OpenScript, CancelPath]);

#[cfg(test)]
mod tests {
    use super::{Axis, Model, Tab, below, process, remote_pid, source};

    #[test]
    fn ssh_needs_an_exact_r_process_prompt() {
        assert_eq!(remote_pid("R[2394]>"), Some(2394));
        assert_eq!(remote_pid("R[2394]+"), Some(2394));
        for other in [
            ">",
            "+",
            "$",
            "R[1]> x",
            "R[0]>",
            "R[+1]>",
            "R[0001]>",
            "R[]>",
            "R[4294967296]>",
        ] {
            assert_eq!(remote_pid(other), None);
        }
    }
    use serde_json::{Value, json};

    #[test]
    fn selection_and_line_are_byte_accurate() {
        let text = "π <- 4\r\nπ * 2\n42";
        assert_eq!(source(text, 2..2), ("π <- 4", Some(9)));
        assert_eq!(source(text, 9..9), ("π * 2", Some(16)));
        assert_eq!(source(text, 0..15), ("π <- 4\r\nπ * 2", None));
        assert_eq!(source(text, 18..18), ("42", None));
        assert_eq!(source("\n", 0..0), ("", Some(1)));
    }

    #[test]
    fn only_a_live_foreground_r_is_a_console() {
        let mut r = json!({"state":"live","created_ms":4,"foreground":{"name":"R","pid":11}});
        assert_eq!(process(&r, "R"), Some((4, 11)));
        r["foreground"]["name"] = json!("bash");
        assert_eq!(process(&r, "R"), None);
        r["foreground"] = Value::Null;
        assert_eq!(process(&r, "R"), None);
    }

    #[test]
    fn right_split_has_its_own_console() {
        let mut model = Model::default();
        model.add_space("s", "Test", "", Tab::new("tb", "Source", "left", "t0"));
        assert!(model.split("left", Axis::Row, "top", "t1"));
        assert!(model.split("top", Axis::Column, "console", "t2"));
        let tab = model.tab("tb").unwrap();
        assert_eq!(below(&tab.root, "top").unwrap().id, "console");
        assert!(below(&tab.root, "left").is_none());
        assert!(below(&tab.root, "console").is_none());
    }
}
