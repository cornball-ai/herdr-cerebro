// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pair an existing terminal with its host-reported room. No Matrix credentials
//! leave the client, and no message is forwarded by switching views.
use super::*;
use cerebro_matrix::{NativeSession, PaneView};
use sha2::{Digest, Sha256};
use std::time::Instant;

#[derive(Default)]
pub(in crate::window) struct RoomLinks {
    account: Option<(String, u128)>,
    by_pane: HashMap<String, Lookup>,
    pub(in crate::window) native: HashMap<String, String>,
    pub(in crate::window) rows: HashMap<String, String>,
    pub(super) showing: Option<String>,
    details: Option<String>,
    sharing: HashMap<String, Instant>,
}

struct Lookup {
    target: Target,
    id: String,
    started: Instant,
    pending: bool,
    room: Option<String>,
}

fn inventory_id(provider: &str, native: &str) -> String {
    format!("{:x}", Sha256::digest(format!("{provider}\n{native}")))
}

fn unique_pane<'a>(rows: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    let mut hits = rows.iter().filter(|(_, room)| room.as_str() == key);
    let first = hits.next()?.0;
    hits.next().is_none().then_some(first)
}

// Status redraws may briefly hide the Codex footer. Only keep the association
// for display, on the same live process, and never use it for dispatch.
fn same_process(target: &Target, generation: u64, address: &str, live: &Value) -> bool {
    target.provider == "codex"
        && target.address == address
        && target.generation == generation
        && live["state"] == "live"
        && agent(live) == Some("codex")
        && live["created_ms"].as_u64() == Some(target.created)
        && live["pid"].as_u64() == Some(target.pid)
}

impl AppWindow {
    fn pane_session(&self, pane: &str, cx: &App) -> Option<(Target, String)> {
        let target = Target::read(self, pane, cx).ok()?;
        let native = if target.provider == "codex" {
            target.source.clone()
        } else {
            // The Claude foreground PID is not a conversation ID.
            let attached = self.attached.get(pane).filter(|a| a.target == target)?;
            cerebro_matrix::attached_session(&attached.view, cx)?
        };
        Some((target, native))
    }

    // Query when a terminal becomes identifiable, never in the keystroke path.
    pub(in crate::window) fn sync_room_links(&mut self, cx: &mut Context<Self>) {
        let Some(chats) = &self.chats else { return };
        let rooms = chats.rooms.clone();
        let account = cerebro_matrix::matrix_account(&rooms, cx);
        if account != self.room_links.account {
            self.room_links = RoomLinks {
                account: account.clone(),
                ..Default::default()
            };
        }
        let helper = chats
            .local
            .as_ref()
            .and_then(|v| cerebro_matrix::session_helper(v, cx));
        let focus = self.model.focused_pane();
        if self.room_links.details != focus {
            self.room_links.details = None;
        }
        self.room_links
            .by_pane
            .retain(|p, _| self.terms.contains_key(p));
        self.room_links.rows.clear();
        self.room_links.native.clear();
        for pane in self.terms.keys() {
            let current = self.pane_session(pane, cx);
            let fresh = current.is_some();
            let Some((target, native)) = current.or_else(|| {
                let cached = self.room_links.by_pane.get(pane)?;
                let address = self.model.address_of(pane)?;
                let live = self.live.get(&address)?;
                (!self.swapped.contains_key(pane)
                    && cached.started.elapsed().as_secs() < 120
                    && same_process(&cached.target, self.core_generation, &address, live))
                .then(|| (cached.target.clone(), cached.target.source.clone()))
            }) else {
                self.room_links.by_pane.remove(pane);
                continue;
            };
            let id = inventory_id(target.provider, &native);
            self.room_links.native.insert(
                pane.clone(),
                format!("native/{}/{}", target.machine.as_deref().unwrap_or(""), id),
            );
            let (Some((owner, instance)), Some(helper)) = (&account, &helper) else {
                continue;
            };
            let instance = *instance;
            let previous = self
                .room_links
                .by_pane
                .get(pane)
                .filter(|entry| entry.target == target && entry.id == id);
            if let Some(room) = previous.and_then(|e| e.room.as_ref())
                && cerebro_matrix::linked_room_available(&rooms, &owner, room, false, cx)
            {
                self.room_links
                    .rows
                    .insert(pane.clone(), format!("matrix/{owner}/{room}"));
            }
            if !fresh || previous.is_some_and(|e| e.pending || e.started.elapsed().as_secs() < 120)
            {
                continue;
            }
            let session = NativeSession {
                id: id.clone(),
                machine: target.machine.clone(),
                provider: target.provider.into(),
                native_id: native,
                helper: helper.clone(),
                title: target.provider.into(),
            };
            let started = Instant::now();
            let room = previous.and_then(|e| e.room.clone());
            self.room_links.by_pane.insert(
                pane.clone(),
                Lookup {
                    target,
                    id,
                    started,
                    pending: true,
                    room,
                },
            );
            let who = owner.clone();
            let p = pane.clone();
            cx.spawn(async move |this, cx| {
                let room = cx
                    .background_spawn(async move { session.linked_room(&who) })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let links = &mut app.room_links;
                    if links.account.as_ref().map(|a| a.1) == Some(instance)
                        && let Some(slot) = links.by_pane.get_mut(&p)
                        && slot.started == started
                    {
                        slot.pending = false;
                        slot.room = room;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let Some((owner, _)) = account else { return };
        // Multiple native targets in the same room cannot replace one another.
        let mut counts = HashMap::<String, usize>::new();
        for key in self.room_links.rows.values() {
            *counts.entry(key.clone()).or_default() += 1;
        }
        self.room_links.rows.retain(|_, key| counts[&*key] == 1);
        if self.room_links.showing.as_ref().is_some_and(|p| {
            Some(p) != focus.as_ref()
                || !self.room_links.rows.contains_key(p)
                || self.room_links.by_pane[p]
                    .room
                    .as_deref()
                    .is_none_or(|room| {
                        !cerebro_matrix::linked_room_available(&rooms, &owner, room, true, cx)
                    })
        }) {
            self.room_links.showing = None;
        }
    }

    fn current_link(&self, pane: &str, cx: &App) -> Option<(String, String)> {
        let links = &self.room_links;
        let entry = links.by_pane.get(pane)?;
        let (owner, instance) = links.account.as_ref()?;
        let rooms = &self.chats.as_ref()?.rooms;
        let (target, native) = self.pane_session(pane, cx)?;
        if !links.rows.contains_key(pane)
            || target != entry.target
            || inventory_id(target.provider, &native) != entry.id
            || cerebro_matrix::matrix_account(rooms, cx)? != (owner.clone(), *instance)
        {
            return None;
        }
        let room = entry.room.as_ref()?;
        cerebro_matrix::linked_room_available(rooms, owner, room, false, cx)
            .then(|| (owner.clone(), room.clone()))
    }

    pub(in crate::window) fn live_agent(&self, pane: &str) -> bool {
        let Some(term) = self.terms.get(pane) else {
            return false;
        };
        self.live.get(&term.address).is_some_and(|record| {
            record["state"] == "live"
                && matches!(agent(record), Some("codex" | "claude" | "claude-code"))
        })
    }

    pub(in crate::window) fn pane_details(
        &self,
        pane: &str,
        cx: &App,
    ) -> Option<cerebro_matrix::ChatDetails> {
        use cerebro_matrix::{ChatDetails, Mirror};
        let links = &self.room_links;
        if links.details.as_deref() != Some(pane) {
            return None;
        }
        let machine = self
            .model
            .address_of(pane)
            .and_then(|address| address.split_once('/').map(|(host, _)| host.to_owned()));
        let session = self.pane_session(pane, cx).map(|(_, id)| id);
        let mirror = if let Some((_, room)) = self.current_link(pane, cx) {
            Mirror::Linked(room)
        } else if links.account.is_none() {
            Mirror::SignedOut
        } else if links.by_pane.get(pane).is_some_and(|lookup| lookup.pending) {
            Mirror::Checking
        } else {
            Mirror::Unavailable
        };
        let space = self.model.space_of(pane).and_then(|s| {
            let sidebar = self.chats.as_ref()?.sidebar.as_ref()?;
            cerebro_matrix::ConversationSidebar::space_line(sidebar, Some(&s.id), cx)
        });
        Some(ChatDetails {
            space,
            machine,
            session,
            mirror,
        })
    }

    fn request_mirror(&mut self, pane: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.room_links.sharing.contains_key(pane) {
            return;
        }
        let attempt = self.prepare_mirror(pane, w, cx);
        if let Err(reason) = attempt {
            self.chat_hint = Some((pane.to_owned(), reason));
        }
        cx.notify();
    }

    fn prepare_mirror(
        &mut self,
        pane: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let chats = self.chats.as_ref().ok_or("Chat is unavailable.")?;
        let account = cerebro_matrix::matrix_account(&chats.rooms, cx)
            .ok_or("Sign in to Matrix to share this conversation.")?;
        let helper = chats
            .local
            .as_ref()
            .and_then(|p| cerebro_matrix::session_helper(p, cx))
            .ok_or("No session helper configured.")?;
        let target = Target::read(self, pane, cx)?;
        // Claude reports a process first. Ask the same read-only observer as
        // Chat for its session ID, leaving the operator's terminal on screen.
        if target.provider == "claude" && self.pane_session(pane, cx).is_none() {
            let visible = self.pane_chat(pane).is_some();
            self.attach_chat(pane, w, cx)?;
            if let Some(a) = self.attached.get_mut(pane) {
                a.visible = visible;
            }
        }
        if self.current_link(pane, cx).is_some() {
            self.switch_pane_view(pane, PaneView::Matrix, w, cx);
        }
        self.model.focus_pane(pane);
        let started = Instant::now();
        self.room_links.sharing.insert(pane.to_owned(), started);
        self.chat_hint = Some((pane.to_owned(), "Checking Matrix room…".into()));
        let p = pane.to_owned();
        cx.spawn(async move |this, cx| {
            let native = loop {
                let Some(value) = this
                    .update(cx, |app, cx| {
                        if app.room_links.sharing.get(&p) != Some(&started)
                            || app.room_links.account.as_ref() != Some(&account)
                            || app.model.focused_pane().as_ref() != Some(&p)
                            || Target::read(app, &p, cx).as_ref() != Ok(&target)
                        {
                            return None;
                        }
                        Some(app.pane_session(&p, cx).map(|(_, id)| id))
                    })
                    .ok()
                    .flatten()
                else {
                    break None;
                };
                if value.is_some() || started.elapsed().as_secs() >= 6 {
                    break value;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
            };
            let result = if let Some(native_id) = native.as_ref() {
                let who = account.0.clone();
                let session = NativeSession {
                    id: inventory_id(target.provider, native_id),
                    native_id: native_id.clone(),
                    machine: target.machine.clone(),
                    provider: target.provider.into(),
                    helper,
                    title: target.provider.into(),
                };
                cx.background_spawn(async move { session.share_matrix(&who) })
                    .await
            } else {
                Err(
                    "Couldn’t confirm the session. Open Chat and check the conversation."
                        .to_string(),
                )
            };
            let _ = this.update(cx, |app, cx| {
                if app.room_links.sharing.get(&p) != Some(&started) {
                    return;
                }
                app.room_links.sharing.remove(&p);
                if app.room_links.account.as_ref() != Some(&account) {
                    return;
                }
                let same = native.as_ref().is_some_and(|id| {
                    app.pane_session(&p, cx)
                        .is_some_and(|(t, s)| t == target && s == *id)
                });
                let message = match result {
                    Ok((room, message)) if same => {
                        // Invalidate any earlier read-only lookup in flight.
                        if let (Some(room), Some(id)) = (room, native) {
                            app.room_links.by_pane.insert(
                                p.clone(),
                                Lookup {
                                    id: inventory_id(target.provider, &id),
                                    target,
                                    room: Some(room),
                                    started: Instant::now(),
                                    pending: false,
                                },
                            );
                        } else {
                            app.room_links.by_pane.remove(&p);
                        }
                        message
                    }
                    Ok(_) => "Terminal changed. Check the original session’s Matrix room.".into(),
                    Err(reason) => reason,
                };
                if app.chat_hint.as_ref().is_some_and(|(pane, _)| pane == &p) {
                    app.chat_hint = Some((p, message));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(in crate::window) fn agent_action(
        &mut self,
        pane: &str,
        action: cerebro_matrix::AgentAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            cerebro_matrix::AgentAction::Share => self.request_mirror(pane, w, cx),
            cerebro_matrix::AgentAction::Show(view) => self.switch_pane_view(pane, view, w, cx),
            cerebro_matrix::AgentAction::ToggleScript => self.open_script(pane, w, cx),
            cerebro_matrix::AgentAction::ToggleDetails => {
                self.model.focus_pane(pane);
                self.room_links.details =
                    (self.room_links.details.as_deref() != Some(pane)).then(|| pane.to_owned());
                cx.notify();
            }
        }
    }

    pub(in crate::window) fn agent_details_key(
        &mut self,
        close: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pane) = self.model.focused_pane() else {
            return false;
        };
        if self.chat_in_pane(&pane).is_some() {
            return self
                .chats
                .as_ref()
                .and_then(|c| c.sidebar.clone())
                .is_some_and(|s| s.update(cx, |s, cx| s.agent_details(close, cx)));
        }
        if close && self.room_links.details.as_ref() != Some(&pane) {
            return false;
        }
        if !close && (self.pane_mode(&pane) == PaneView::Matrix || !self.live_agent(&pane)) {
            return false;
        }
        self.agent_action(&pane, cerebro_matrix::AgentAction::ToggleDetails, w, cx);
        true
    }

    pub(in crate::window) fn reveal_linked_chat(
        &mut self,
        target: &cerebro_matrix::SpaceTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use cerebro_matrix::{ChatPlacement, SpaceTarget};
        let (key, placement) = match target {
            SpaceTarget::Chat { key, placement, .. } => (key, placement),
            SpaceTarget::Other(id) if id.starts_with("terminal/") => (id, &ChatPlacement::Existing),
            _ => return false,
        };
        let pane = if let Some(p) = key.strip_prefix("terminal/") {
            p.to_owned()
        } else if key.starts_with("native/") {
            let Some(p) = unique_pane(&self.room_links.native, key) else {
                return false;
            };
            p.to_owned()
        } else {
            // A Matrix link may point at a live agent. Require an exact room
            // match before reusing its pane. Human rooms keep their own route.
            let Some(p) = unique_pane(&self.room_links.rows, key) else {
                return false;
            };
            let Some((owner, room)) = self.current_link(p, cx) else {
                return false;
            };
            if *key != format!("matrix/{owner}/{room}") {
                return false;
            }
            p.to_owned()
        };
        if !matches!(placement, ChatPlacement::Existing) {
            let machine = self.model.space_of(&pane).and_then(|s| s.machine.clone());
            if let Err(why) = self.require_document(machine.as_deref()) {
                if let Some(side) = self.chats.as_ref().and_then(|c| c.sidebar.as_ref()) {
                    side.update(cx, |s, cx| s.terminal_error(why, cx));
                }
                return true;
            }
        }
        let Some(tab) =
            crate::cerebro::WorkspaceChats::place_terminal(&mut self.model, &pane, placement)
        else {
            return true;
        };
        self.model.focus_pane(&pane);
        self.run("tab.select", json!({"id":tab}), w, cx);
        if matches!(placement, ChatPlacement::Existing | ChatPlacement::Picked)
            && self.live_agent(&pane)
        {
            self.switch_pane_view(&pane, PaneView::Chat, w, cx);
        }
        if !matches!(placement, ChatPlacement::Existing) {
            self.publish(cx);
            self.save();
        }
        cx.notify();
        true
    }

    pub(in crate::window) fn pane_mode(&self, pane: &str) -> PaneView {
        if self.room_links.showing.as_deref() == Some(pane) {
            PaneView::Matrix
        } else if self.pane_chat(pane).is_some() {
            PaneView::Chat
        } else {
            PaneView::Terminal
        }
    }

    pub(in crate::window) fn pane_content(&self, pane: &str) -> Option<&AnyView> {
        if self.pane_mode(pane) == PaneView::Matrix {
            return Some(&self.chats.as_ref()?.rooms);
        }
        self.pane_chat(pane)
    }

    pub(in crate::window) fn read_attached_chat(
        &self,
        pane: &str,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane_mode(pane) == PaneView::Chat
            && self.model.focused_pane().as_deref() == Some(pane)
            && let Some((owner, room)) = self.current_link(pane, cx)
            && let Some(chats) = &self.chats
        {
            cerebro_matrix::read_linked_chat(&chats.rooms, &owner, &room, w, cx);
        }
    }

    pub(in crate::window) fn switch_pane_view(
        &mut self,
        pane: &str,
        mode: PaneView,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_script(pane);
        self.room_links.details = None;
        if mode == PaneView::Matrix {
            let Some((owner, room)) = self.current_link(pane, cx) else {
                return;
            };
            let Some(chats) = &self.chats else { return };
            if !cerebro_matrix::open_linked_room(&chats.rooms, &owner, &room, w, cx) {
                return;
            }
            self.room_links.showing = Some(pane.to_owned());
        } else {
            self.room_links.showing = None;
            if (mode == PaneView::Chat) != self.pane_chat(pane).is_some() {
                self.toggle_chat(pane, w, cx);
                return;
            }
        }
        self.model.focus_pane(pane);
        self.focused_pane = Some(pane.to_owned());
        self.synced_model_pane = self.model.focused_pane();
        self.read_attached_chat(pane, w, cx);
        if let Some(focus) = self.pane_focus(pane, cx) {
            focus.focus(w, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, inventory_id, same_process, unique_pane};

    #[test]
    fn a_temporary_footer_gap_is_scoped_to_one_live_terminal() {
        let target = Target {
            address: "host/t4".into(),
            machine: Some("host".into()),
            generation: 8,
            created: 42,
            pid: 1234,
            channel: 1,
            provider: "codex",
            source: "thread".into(),
        };
        let live = serde_json::json!({
            "state":"live", "report":{"app":"codex"}, "pid":1234, "created_ms":42
        });
        assert!(same_process(&target, 8, "host/t4", &live));
        assert!(!same_process(&target, 9, "host/t4", &live));
        assert!(!same_process(&target, 8, "other/t4", &live));
        for field in ["state", "report", "pid", "created_ms"] {
            let mut changed = live.clone();
            changed[field] = serde_json::Value::Null;
            assert!(!same_process(&target, 8, "host/t4", &changed));
        }
    }
    use std::collections::HashMap;

    #[test]
    fn a_room_never_selects_an_arbitrary_terminal() {
        let mut rows = HashMap::from([("p1".into(), "matrix/@user:test/!a:test".into())]);
        assert_eq!(unique_pane(&rows, "matrix/@user:test/!a:test"), Some("p1"));
        assert_eq!(unique_pane(&rows, "matrix/@other:test/!a:test"), None);
        rows.insert("p2".into(), "matrix/@user:test/!a:test".into());
        assert_eq!(unique_pane(&rows, "matrix/@user:test/!a:test"), None);
    }

    #[test]
    fn inventory_hash_includes_the_harness() {
        assert_ne!(inventory_id("codex", "abc"), inventory_id("claude", "abc"));
        assert_eq!(
            inventory_id("codex", "abc"),
            "d999b67830bd5ae7e6d0c6f47cc2b5f43ed868ee3ccf5a04b9881c7cf3600908"
        );
    }
}
