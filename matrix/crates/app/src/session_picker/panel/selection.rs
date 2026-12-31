// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local sidebar selection. A checked row follows its visibility key across
//! live reordering. Search and filters limit both Select all and the write.
use super::*;
use gpui_kit::component::{Sizable, checkbox::Checkbox};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Selection {
    checked: HashSet<String>,
    anchor: Option<String>,
    order: Vec<String>,
    restoring: bool,
}

impl Selection {
    fn refresh(&mut self, rows: &[Conversation]) {
        self.order = rows.iter().map(Conversation::visibility_key).collect();
        let visible: HashSet<_> = self.order.iter().collect();
        self.checked.retain(|id| visible.contains(id));
        self.anchor = self.anchor.take().filter(|id| visible.contains(id));
    }

    fn toggle(&mut self, id: String, shift: bool) {
        if shift && let Some(anchor) = &self.anchor {
            let index = |key: &str| self.order.iter().position(|k| k == key);
            if let (Some(a), Some(b)) = (index(anchor), index(&id)) {
                self.checked
                    .extend(self.order[a.min(b)..=a.max(b)].iter().cloned());
                return;
            }
        }
        if !self.checked.remove(&id) {
            self.checked.insert(id.clone());
        }
        self.anchor = Some(id);
    }

    fn all(&self) -> bool {
        !self.order.is_empty() && self.order.iter().all(|k| self.checked.contains(k))
    }

    fn toggle_all(&mut self) {
        self.anchor = None;
        if self.all() {
            self.checked.clear();
        } else {
            self.checked.extend(self.order.iter().cloned());
        }
    }

    fn apply(&self, local: &mut HashMap<String, Local>) {
        for key in &self.checked {
            local.entry(key.clone()).or_default().hidden = !self.restoring;
        }
    }
}

impl Panel {
    pub(in crate::session_picker) fn sync_selection(&mut self, rows: &[Conversation]) -> bool {
        let Some(batch) = &mut self.selection else {
            return false;
        };
        if batch.restoring != (self.filter == Filter::Hidden) {
            self.selection = None;
            return false;
        }
        batch.refresh(rows);
        true
    }
}

impl ConversationSidebar {
    fn begin_selection(&mut self, first: Option<String>, cx: &mut Context<Self>) {
        self.panel.rename = None;
        self.panel.pending = None;
        let mut batch = Selection {
            restoring: self.panel.filter == Filter::Hidden,
            ..Default::default()
        };
        if let Some(key) = first {
            batch.toggle(key, false);
        }
        self.panel.selection = Some(batch);
        cx.notify();
    }

    pub(in crate::session_picker) fn select_click(
        &mut self,
        row: &Conversation,
        mods: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(batch) = &mut self.panel.selection {
            batch.toggle(row.visibility_key(), mods.shift);
            cx.notify();
        } else if mods.control || mods.platform {
            self.begin_selection(Some(row.visibility_key()), cx);
        } else {
            return false;
        }
        true
    }

    pub(in crate::session_picker) fn selection_box(
        &self,
        row: &Conversation,
        cx: &mut Context<Self>,
    ) -> Option<Checkbox> {
        let batch = self.panel.selection.as_ref()?;
        let id = row.visibility_key();
        Some(
            Checkbox::new(SharedString::from(format!("check-{}", row.key())))
                .accessibility_label(format!("Select {}", row.title))
                .checked(batch.checked.contains(&id))
                .on_click(cx.listener(move |side, _, w, cx| {
                    cx.stop_propagation();
                    if let Some(batch) = &mut side.panel.selection {
                        batch.toggle(id.clone(), w.modifiers().shift);
                        cx.notify();
                    }
                })),
        )
    }

    fn apply_selection(&mut self, cx: &mut Context<Self>) {
        let rows = self.panel.rows(self, cx);
        self.panel.sync_selection(&rows);
        let Some(batch) = &self.panel.selection else {
            return;
        };
        if !batch.checked.is_empty() {
            // Write once, keeping both the list and selection intact on failure.
            let mut next = self.panel.local.clone();
            batch.apply(&mut next);
            match persist(&next) {
                Ok(()) => {
                    self.panel.local = next;
                    self.panel.selection = None;
                }
                Err(e) => self.panel.notice = Some(format!("Couldn’t save chat settings. {e}")),
            }
        }
        cx.notify();
    }

    pub(super) fn select_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("select-conversations")
            .ghost()
            .label("Select")
            .tooltip("Select multiple · Ctrl+click a row to start")
            .on_click(cx.listener(|side, _, _, cx| side.begin_selection(None, cx)))
    }

    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let batch = self.panel.selection.as_ref()?;
        let count = batch.checked.len();
        let action = if batch.restoring { "Restore" } else { "Hide" };
        Some(
            h_flex()
                .w_full()
                .flex_none()
                .items_center()
                .justify_between()
                .px_2()
                .py_1()
                .child(
                    Button::new("select-all")
                        .ghost()
                        .small()
                        .label(if batch.all() {
                            "Clear all"
                        } else {
                            "Select all"
                        })
                        .tooltip("Current results only · Shift+click to select a range")
                        .disabled(batch.order.is_empty())
                        .on_click(cx.listener(|side, _, _, cx| {
                            if let Some(batch) = &mut side.panel.selection {
                                batch.toggle_all();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new("apply-selection")
                        .primary()
                        .small()
                        .label(format!("{action} ({count})"))
                        .disabled(count == 0)
                        .on_click(cx.listener(|side, _, _, cx| side.apply_selection(cx))),
                )
                .child(
                    Button::new("cancel-selection")
                        .ghost()
                        .small()
                        .label("Cancel")
                        .tooltip("Cancel selection  Esc")
                        .on_click(cx.listener(|side, _, _, cx| {
                            side.panel.selection = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

pub(in crate::session_picker) fn menu_item(
    side: WeakEntity<ConversationSidebar>,
    row: &Conversation,
) -> PopupMenuItem {
    let key = row.visibility_key();
    PopupMenuItem::new("Select multiple").on_click(move |_, _, cx| {
        let _ = side.update(cx, |side, cx| side.begin_selection(Some(key.clone()), cx));
    })
}

#[cfg(test)]
mod tests {
    use super::{Conversation, Facts, HashMap, HashSet, Local, Selection};

    fn row(name: &str, visibility: &str) -> Conversation {
        Conversation {
            title: name.to_owned(),
            space: Some("terminal/host/p1".into()),
            facts: Facts {
                visibility_id: Some(visibility.to_owned()),
                ..Default::default()
            },
            room: None,
            session: None,
            activity: None,
            pinned: false,
            time: 0,
            owner: String::new(),
        }
    }

    #[test]
    fn selection_tracks_identity_through_reordering_and_never_follows_a_reused_pane() {
        let mut batch = Selection::default();
        let a = row("Same", "native/a");
        let b = row("Same", "native/b");
        batch.refresh(&[a.clone(), b.clone()]);
        batch.toggle(a.visibility_key(), false);
        batch.refresh(&[b, a]);
        assert_eq!(batch.checked, HashSet::from(["native/a".to_owned()]));
        batch.refresh(&[row("Same", "native/new")]);
        assert!(batch.checked.is_empty() && batch.anchor.is_none());
    }

    #[test]
    fn only_matching_rows_are_hidden_and_restore_preserves_other_preferences() {
        let rows = [
            row("a", "space/host/sp1"),
            row("b", "matrix/@user:test/!b:test"),
            row("c", "native/c"),
            row("d", "native/d"),
        ];
        let mut batch = Selection::default();
        batch.refresh(&rows);
        batch.toggle(rows[3].visibility_key(), false);
        batch.toggle(rows[1].visibility_key(), true);
        assert_eq!(batch.checked.len(), 3);
        batch.refresh(&rows[..2]);
        assert_eq!(batch.checked.len(), 1);
        batch.toggle_all();
        assert!(batch.all());
        let mut data = HashMap::new();
        data.insert(
            rows[1].visibility_key(),
            Local {
                pinned: true,
                ..Default::default()
            },
        );
        batch.apply(&mut data);
        assert_eq!(data.len(), 2);
        assert!(data.values().all(|prefs| prefs.hidden));
        batch.restoring = true;
        batch.apply(&mut data);
        assert!(data.values().all(|prefs| !prefs.hidden));
        assert!(data[&rows[1].visibility_key()].pinned);
        batch.toggle_all();
        assert!(batch.checked.is_empty());
    }
}
