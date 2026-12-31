// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Workspace actions always carry the layout ID, including its remote machine
//! prefix. Matrix room names, terminal titles and session IDs are separate.
use super::*;

pub(super) struct Rename {
    id: String,
    input: Entity<InputState>,
}

pub(in crate::session_picker) fn owner<'a>(
    row: &Conversation,
    spaces: &'a [ChatSpace],
) -> Option<&'a ChatSpace> {
    let key = row.key();
    spaces
        .iter()
        .find(|s| s.id == key)
        .or_else(|| spaces.iter().find(|s| s.keys.contains(&key)))
        .or_else(|| {
            let room = row.room_key()?;
            spaces.iter().find(|s| s.keys.contains(&room))
        })
}

pub(super) fn matches_space(row: &Conversation, spaces: &[ChatSpace], query: &str) -> bool {
    owner(row, spaces)
        .is_some_and(|s| s.id.eq_ignore_ascii_case(query) || s.name.to_lowercase().contains(query))
}

pub(in crate::session_picker) fn actions(
    menu: PopupMenu,
    side: WeakEntity<ConversationSidebar>,
    space: &ChatSpace,
) -> PopupMenu {
    let id = space.id.clone();
    let copy = id.clone();
    let copied = format!("Copied Space ID for {}", space.name);
    menu.item(
        PopupMenuItem::new("Copy Space ID")
            .icon(IconName::Copy)
            .on_click(move |_, w, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                crate::ui::toast(copied.clone(), w, cx);
            }),
    )
    .item(
        PopupMenuItem::new("Rename Space…")
            .icon(IconName::SquarePen)
            .on_click(move |_, w, cx| begin(&side, &id, w, cx)),
    )
    .separator()
}

fn begin(side: &WeakEntity<ConversationSidebar>, id: &str, w: &mut Window, cx: &mut App) {
    // Let the context menu return focus before focusing the inline editor.
    let (side, id) = (side.clone(), id.to_owned());
    w.defer(cx, move |w, cx| {
        let _ = side.update(cx, |s, cx| {
            let Some(space) = s.spaces.iter().find(|space| space.id == id) else {
                return;
            };
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("Space name"));
            input.update(cx, |field, cx| {
                field.set_value(space.name.clone(), w, cx);
                field.select_all(w, cx);
            });
            input.read(cx).focus_handle(cx).focus(w, cx);
            cx.subscribe_in(&input, w, |side, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    side.rename_space(w, cx);
                }
                cx.notify();
            })
            .detach();
            s.panel.rename = Some(Rename { id, input });
            cx.notify();
        });
    });
}

impl ConversationSidebar {
    pub fn space_line(side: &Entity<Self>, id: Option<&str>, cx: &App) -> Option<AnyElement> {
        let space = side
            .read(cx)
            .spaces
            .iter()
            .find(|s| id.map_or(s.active, |wanted| s.id == wanted))?;
        let id = space.id.clone();
        let weak = side.downgrade();
        Some(
            h_flex()
                .gap_2()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Space"))
                .child(div().min_w_0().truncate().child(space.name.clone()))
                .child(div().min_w_0().truncate().child(id.clone()))
                .child(crate::ui::copy_button(
                    "copy-space-id",
                    "Copy Space ID",
                    id.clone().into(),
                ))
                .child(
                    Button::new("rename-space")
                        .ghost()
                        .label("Rename Space")
                        .on_click(move |_, w, cx| begin(&weak, &id, w, cx)),
                )
                .into_any_element(),
        )
    }

    fn rename_space(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.panel.rename else {
            return;
        };
        let name = edit.input.read(cx).value().trim().to_owned();
        if name.is_empty() || name.chars().any(char::is_control) {
            return;
        }
        let id = edit.id.clone();
        self.panel.rename = None;
        cx.notify();
        let reveal = self.reveal.clone();
        w.defer(cx, move |w, cx| {
            reveal(SpaceTarget::RenameSpace { id, name }, w, cx)
        });
    }

    pub(super) fn rename_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.panel.rename.as_ref()?;
        let name = edit.input.read(cx).value();
        let valid = !name.trim().is_empty() && !name.chars().any(char::is_control);
        Some(
            v_flex()
                .p_2()
                .gap_1()
                .rounded_md()
                .bg(cx.theme().secondary)
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Rename Space"),
                        )
                        .child(div().min_w_0().truncate().text_sm().child(edit.id.clone()))
                        .child(crate::ui::copy_button(
                            "edit-space-id",
                            "Copy Space ID",
                            edit.id.clone().into(),
                        )),
                )
                .child(Input::new(&edit.input).aria_label("Space name"))
                .child(
                    h_flex()
                        .gap_1()
                        .justify_end()
                        .child(
                            Button::new("cancel-space-name")
                                .ghost()
                                .label("Cancel")
                                .on_click(cx.listener(|side, _, _, cx| {
                                    side.panel.rename = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("save-space-name")
                                .primary()
                                .label("Save")
                                .disabled(!valid)
                                .on_click(cx.listener(|side, _, w, cx| side.rename_space(w, cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatSpace, Conversation, Facts, matches_space, owner};

    #[test]
    fn both_row_layouts_use_the_owning_space_even_if_another_is_selected() {
        let space = |host: &str| ChatSpace {
            id: format!("{host}/sp1"),
            name: "Cornball".into(),
            keys: vec![format!("terminal/{host}/p1"), format!("terminal/{host}/p2")],
            active: host == "other",
            machine: Some(host.into()),
        };
        let spaces = [space("other"), space("work")];
        let mut row = Conversation {
            space: Some("terminal/work/p2".into()),
            room: None,
            title: "Build".into(),
            time: 0,
            pinned: false,
            owner: String::new(),
            session: None,
            facts: Facts::default(),
            activity: None,
        };
        assert_eq!(owner(&row, &spaces).unwrap().id, "work/sp1");
        assert!(matches_space(&row, &spaces, "work/sp1"));
        assert!(matches_space(&row, &spaces, "cornball"));
        assert!(!matches_space(&row, &spaces, "other/sp1"));
        row.space = Some("work/sp1".into());
        assert_eq!(owner(&row, &spaces).unwrap().id, "work/sp1");
        row.space = None;
        row.room = Some("!unopened:test".into());
        assert!(owner(&row, &spaces).is_none());
    }
}
