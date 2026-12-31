// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A room's optional shell is a navigation target in this Space. It has
//! no Matrix credentials, message forwarding, or agent-session binding.
use super::*;
use crate::cerebro::WorkspaceChats;

const SOURCE: &str = "cerebroRoomShell";

pub(super) fn chat_pane(tab: &Tab) -> Option<&str> {
    tab.root.panes().into_iter().find_map(|node| match node.content()? {
        Content::Mod { name, .. } if WorkspaceChats::owns(name) => Some(node.id.as_str()),
        _ => None,
    })
}

pub(super) fn room_key(tab: &Tab) -> Option<&str> {
    WorkspaceChats::tab_key(tab).filter(|key| key.starts_with("matrix/"))
}

pub(super) fn link_shell(tab: &mut Tab, source: &Tab, pane: &str, address: &str) {
    // Keep only local layout IDs. A terminal can be moved, split or replaced.
    tab.rest.insert(SOURCE.into(), json!({
        "tab": source.id, "pane": pane, "terminal": address
    }));
}

fn shell_in<'a>(tab: &'a Tab, source: &Tab) -> Option<&'a str> {
    let link = tab.rest.get(SOURCE)?;
    let pane = link["pane"].as_str()?;
    (link["tab"] == source.id && tab.root.find(pane)?.terminal()? == link["terminal"].as_str()?)
        .then_some(pane)
}

fn shell_target(space: &model::Space, room: &Tab) -> Option<String> {
    if let Some(pane) = space.tabs.iter().find_map(|tab| shell_in(tab, room)) {
        return Some(pane.to_owned());
    }
    // A single adjacent split is unambiguous. Never guess between two shells.
    let panes = room.root.terminals();
    (panes.len() == 1).then(|| panes[0].id.clone())
}

pub(crate) fn source_room<'a>(space: &'a model::Space, tab: &'a Tab, pane: &str) -> Option<&'a Tab> {
    if space.machine.is_some() || tab.root.find(pane)?.terminal().is_none() {
        return None;
    }
    let room = if room_key(tab).is_some() {
        tab
    } else {
        let id = tab.rest.get(SOURCE)?.get("tab")?.as_str()?;
        let room = space.tab(id)?;
        // Splits added to this terminal tab belong to the same room while
        // the original shell is still there. Don't adopt a reused address.
        shell_in(tab, room)?;
        room
    };
    chat_pane(room)?;
    room_key(room)?;
    Some(room)
}

impl AppWindow {
    pub(super) fn focus_room_from_shell(
        &mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let source = self.model.space_of(pane)
            .and_then(|s| source_room(s, self.model.tab_of(pane)?, pane))
            .and_then(chat_pane)
            .map(str::to_owned);
        let Some(source) = source else {
            return false;
        };
        self.run("pane.focus", json!({"pane":source}), window, cx);
        true
    }

    pub(super) fn show_chat_terminal(
        &mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(space) = self.model.active_space().filter(|s| s.machine.is_none()) else { return };
        let Some(tab) = space.active_tab().filter(|t| chat_pane(t) == Some(pane)) else { return };
        let Some(side) = self.chats.as_ref().and_then(|c| c.sidebar.clone()) else { return };
        let Some(key) = WorkspaceChats::tab_key(tab) else { return };
        if key.starts_with("native/") {
            if let Some(session) = side.read(cx).active_session(cx).filter(|s| s.chat_key() == key) {
                self.open_conversation_terminal(session, window, cx);
            }
            return;
        }
        let Some(key) = room_key(tab).map(str::to_owned) else { return };
        if let Some(target) = shell_target(space, tab) {
            self.run("pane.focus", json!({"pane":target}), window, cx);
            return;
        }
        if self.chats.as_ref().is_some_and(|c| c.links.opening.contains(&key)) {
            return;
        }
        // A new private shell follows the same local launch path as Ctrl+T.
        let prepared = self.require_document(None).and_then(|_| {
            self.prepare_tab(None, "Terminal", None, None, None, true, window)
        });
        match prepared {
            Ok(mut launch) => {
                if let LaunchTarget::Tab { chat, .. } = &mut launch.target {
                    if let Some(c) = &mut self.chats {
                        c.links.opening.insert(key.clone());
                    }
                    *chat = Some(key);
                }
                self.start_launch(launch, "tab.new", None, window, cx);
            }
            Err(error) => self.command_error("tab.new", &error, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Axis, Model, Tab, WorkspaceChats, chat_pane, link_shell, shell_target, source_room};
    use cerebro_matrix::{ChatPlacement, SpaceTarget};

    fn room(model: &mut Model, key: &str, placement: ChatPlacement) -> String {
        WorkspaceChats::chat_tab(model, &SpaceTarget::Chat {
            key: format!("matrix/@owner:test/{key}"),
            title: "Dinner".into(),
            linked_room: None,
            placement,
        }).unwrap()
    }

    #[test]
    fn room_shell_survives_layout_reload_but_not_address_reuse() {
        let mut model = Model::default();
        let a = room(&mut model, "a", ChatPlacement::Existing);
        let space = model.space_of(&a).unwrap().id.clone();
        let b = room(&mut model, "b", ChatPlacement::In(space.clone()));
        let mut shell = Tab::new("ts", "Terminal", "ps", "t1");
        link_shell(&mut shell, model.tab(&a).unwrap(), "ps", "t1");
        model.add_tab(&space, shell.clone());
        let doc = crate::mirror::Document::capture(&model, None);
        let mut restored = Model::default();
        doc.replace(&mut restored, None);
        assert!(restored.split("ps", Axis::Column, "lower", "t3"));
        let s = restored.space(&space).unwrap();
        let t = s.tab("ts").unwrap();
        assert_eq!(source_room(s, t, "lower").unwrap().id, a);
        assert_eq!(shell_target(s, s.tab(&a).unwrap()).as_deref(), Some("ps"));
        assert_eq!(shell_target(s, s.tab(&b).unwrap()), None);
        assert_eq!(source_room(s, t, "ps").unwrap().id, a);
        shell.root = Tab::new("ts", "Terminal", "ps", "t2").root;
        assert!(source_room(s, &shell, "ps").is_none());
        restored.remove_tab(&a);
        let s = restored.space(&space).unwrap();
        assert!(source_room(s, s.tab("ts").unwrap(), "ps").is_none());
    }

    #[test]
    fn split_shell_can_return_to_its_chat_without_guessing_between_terminals() {
        let mut model = Model::default();
        let id = room(&mut model, "a", ChatPlacement::Existing);
        let chat = chat_pane(model.tab(&id).unwrap()).unwrap().to_owned();
        assert!(model.split(&chat, Axis::Row, "ps", "t1"));
        let s = model.space_of(&id).unwrap();
        assert_eq!(shell_target(s, s.tab(&id).unwrap()).as_deref(), Some("ps"));
        assert!(model.split(&chat, Axis::Column, "ps2", "t2"));
        let s = model.space_of(&id).unwrap();
        assert_eq!(shell_target(s, s.tab(&id).unwrap()), None);
        for p in ["ps", "ps2"] {
            assert_eq!(source_room(s, s.tab(&id).unwrap(), p).and_then(chat_pane), Some(chat.as_str()));
        }
    }
}
