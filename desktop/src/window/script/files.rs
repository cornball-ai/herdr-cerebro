// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files are local to the app, even when the R console runs over SSH.
use super::*;

impl AppWindow {
    pub(super) fn hide_path(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.scripts.get_mut(pane).filter(|s| s.visible) {
            s.file_mode = None;
            s.editor.focus_handle(cx).focus(w, cx);
            cx.notify();
        }
    }

    pub(super) fn script_path(
        &mut self,
        pane: &str,
        save: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.scripts.get_mut(pane).filter(|s| s.visible && !s.busy) else {
            return;
        };
        if save && (s.file_mode == Some(true) || (s.file_mode.is_none() && s.saved.is_some())) {
            self.script_file(pane, true, w, cx);
            return;
        }
        let path = s
            .saved
            .as_ref()
            .map(|(p, _)| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        s.file_mode = Some(save);
        s.path.update(cx, |p, cx| p.set_value(path, w, cx));
        s.path.focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn script_file(
        &mut self,
        pane: &str,
        save: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.scripts.get_mut(pane).filter(|s| s.visible && !s.busy) else {
            return;
        };
        cx.notify();
        let name = s.path.read(cx).value();
        // A cancelled path entry must never redirect the next Ctrl+S.
        let path = if save
            && s.file_mode.is_none()
            && let Some((path, _)) = &s.saved
        {
            path.clone()
        } else {
            match name.trim() {
                "" => {
                    s.note = "Enter a local path, such as ~/script.R.".into();
                    s.path.focus_handle(cx).focus(w, cx);
                    return;
                }
                value => PathBuf::from(home()).join(value.strip_prefix("~/").unwrap_or(value)),
            }
        };
        let text = s.editor.read(cx).value();
        if !save && s.saved.as_ref().map_or("", |(_, old)| old.as_str()) != text.as_ref() {
            s.note = "Save your changes before opening another script.".into();
            return;
        }
        let expected = s
            .saved
            .as_ref()
            .filter(|(p, _)| *p == path)
            .map(|(_, old)| old.clone());
        let before = text.clone();
        s.busy = true;
        let job = cx.background_executor().spawn(async move {
            if save {
                crate::mod_files::write(&path, &text, expected.as_deref())?;
                Ok((path, text.to_string()))
            } else {
                let data =
                    crate::mod_files::read(&path)?.ok_or_else(|| "File not found.".to_owned())?;
                Ok::<_, String>((path, data))
            }
        });
        let pane = pane.to_owned();
        let editor = s.editor.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(s) = a.scripts.get_mut(&pane).filter(|s| s.editor == editor) else {
                    return;
                };
                s.busy = false;
                cx.notify();
                match result {
                    Ok((path, data)) => {
                        if !save {
                            if s.editor.read(cx).value() != before {
                                s.note = "Draft changed. Kept the current editor contents.".into();
                                return;
                            }
                            s.editor
                                .update(cx, |e, cx| e.set_value(data.clone(), w, cx));
                            s.path.update(cx, |p, cx| {
                                p.set_value(path.to_string_lossy().into_owned(), w, cx)
                            });
                        }
                        s.dirty = save && s.editor.read(cx).value().as_ref() != data.as_str();
                        s.note = if save && !s.dirty {
                            format!("Saved {}", path.display())
                        } else {
                            String::new()
                        };
                        s.file_mode = None;
                        s.saved = Some((path, data));
                        if s.visible && a.model.focused_pane().as_deref() == Some(&pane) {
                            editor.focus_handle(cx).focus(w, cx);
                        }
                    }
                    Err(e) => s.note = e,
                }
            });
        })
        .detach();
    }
}
