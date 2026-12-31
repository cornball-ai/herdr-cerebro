//! Local prototype binding. Its source is the operator, never a Matrix member or event.
use crate::hc::Core;
use crate::terminal::TerminalView;
use gpui::prelude::*;
use gpui::{AnyView, App, AppContext, AssetSource, Context, Render, SharedString, Window};
use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

pub const LIVE: &str = "--cerebro";
pub const DEMO: &str = "--cerebro-demo";

#[derive(Clone, Deserialize)]
pub(crate) struct Binding {
    #[serde(default)]
    matrix: Option<cerebro_matrix::RoomBinding>,
    native_session: String,
    address: String,
    created_ms: u64,
    core_id: String,
    pid: u64,
}

impl Binding {
    pub(crate) fn accepts(&self, term: &Value) -> bool {
        let labels = &term["labels"];
        !self.native_session.is_empty()
            && self.created_ms != 0
            && self.pid != 0
            && term["state"] == "live"
            && term["address"] == self.address
            && term["pid"].as_u64() == Some(self.pid)
            && term["created_ms"].as_u64() == Some(self.created_ms)
            && labels["cerebro.native"] == self.native_session
            && self.matrix.as_ref().is_none_or(|m| {
                labels["cerebro.room"] == m.room
                    && labels["cerebro.owner"] == m.owner
                    && labels["cerebro.device"] == m.device
                    && labels["cerebro.thread"].as_str() == m.root.as_deref()
            })
    }
}

struct Pane(gpui::Entity<TerminalView>);

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        crate::window::shown_terminal(&self.0, cx)
    }
}

fn terminal_factory(core: &Arc<Core>, b: &Binding) -> Option<cerebro_matrix::TerminalFactory> {
    if b.core_id.is_empty() || core.hello["core"]["id"] != b.core_id {
        return None;
    }
    let core = core.clone();
    let b = b.clone();
    Some(Rc::new(move |_, cx| {
        let terminal = cx.new(|cx| {
            let mut t = TerminalView::attach(core.clone(), b.address.clone(), (100, 30), cx);
            t.cerebro_binding = Some(b.clone());
            cx.on_release(|terminal, _| terminal.detach()).detach();
            t
        });
        let focus = terminal.read(cx).focus_target(cx);
        (cx.new(|_| Pane(terminal)).into(), focus)
    }))
}

const ROOMS: &str = "twayblade.rooms";
const NATIVE: &str = "twayblade.native";
const LOCAL: &str = "twayblade.local-sessions";

pub(crate) struct WorkspaceChats {
    pub links: TerminalLinks,
    pub rooms: AnyView,
    native: Option<SessionPane>,
    pub local: Option<AnyView>,
    pub settings_panel: Option<AnyView>,
    pub settings_section: String,
    pub sidebar: Option<gpui::Entity<cerebro_matrix::ConversationSidebar>>,
}

// Navigation only. These links never supply an agent ID for sending text or
// a terminal address for attaching. Both views keep their own input path.
#[derive(Default)]
pub(crate) struct TerminalLinks {
    by_chat: std::collections::HashMap<String, (String, String)>,
    choosing: Option<(String, String, String)>,
    pub opening: std::collections::HashSet<String>,
}

impl TerminalLinks {
    pub fn pair(&mut self, key: String, pane: String, address: String) {
        self.by_chat.retain(|_, (id, _)| *id != pane);
        self.by_chat.insert(key, (pane, address));
    }

    pub fn terminal(&self, key: &str, model: &crate::model::Model) -> Option<String> {
        let (pane, address) = self.by_chat.get(key)?;
        (model.address_of(pane).as_ref() == Some(address)).then(|| pane.clone())
    }

    pub fn chat(&self, pane: &str, address: &str) -> Option<String> {
        self.by_chat
            .iter()
            .find_map(|(key, (p, a))| (p == pane && a == address).then(|| key.clone()))
    }

    pub fn choose(&mut self, tab: String, pane: String, address: String) {
        self.choosing = Some((tab, pane, address));
    }

    pub fn finish_choice(
        &mut self,
        model: &mut crate::model::Model,
        target: &mut cerebro_matrix::SpaceTarget,
    ) {
        use cerebro_matrix::{ChatPlacement, SpaceTarget};
        let Some((tab, pane, address)) = self.choosing.take() else {
            return;
        };
        let SpaceTarget::Chat { key, placement, .. } = target else {
            return;
        };
        if *placement != ChatPlacement::Picked
            || !key.starts_with("native/")
            || model.active_tab().is_none_or(|t| t.id != tab)
            || !model
                .active_space()
                .is_some_and(WorkspaceChats::is_launcher)
            || model.address_of(&pane).as_ref() != Some(&address)
        {
            return;
        }
        let Some(space) = model.space_of(&pane) else {
            return;
        };
        // Keep existing chat groups intact. Remote layouts store only the
        // terminal, never local conversation data.
        let existing = model
            .spaces
            .iter()
            .any(|s| WorkspaceChats::keys(s).contains(&key.as_str()));
        if existing || space.machine.is_none() {
            if !existing {
                *placement = ChatPlacement::In(space.id.clone());
            }
            model.remove_tab(&tab);
        }
        self.pair(key.clone(), pane, address);
    }
}

struct SessionPane {
    id: String,
    provider: String,
    title: String,
    terminal: Option<Binding>,
    view: AnyView,
}

impl WorkspaceChats {
    fn contains(tab: &crate::model::Tab, kind: &str) -> bool {
        tab.root.walk().into_iter().any(|node| {
            matches!(node.content(), Some(crate::layout::Content::Mod { name, .. }) if name == kind)
        })
    }

    pub(crate) fn tab_key(tab: &crate::model::Tab) -> Option<&str> {
        tab.rest.get("cerebroChat")?.as_str()
    }

    // Keep a link to a lone chat when it closes but a terminal stays open.
    fn keys(space: &crate::model::Space) -> Vec<&str> {
        if space.machine.is_some() {
            return vec![];
        }
        let keys: Vec<_> = space.tabs.iter().filter_map(Self::tab_key).collect();
        if !keys.is_empty() {
            return keys;
        }
        space
            .rest
            .get("cerebroChat")
            .and_then(Value::as_str)
            .into_iter()
            .collect()
    }

    fn is_launcher(s: &crate::model::Space) -> bool {
        s.machine.is_none()
            && Self::keys(s).is_empty()
            && s.tabs.iter().any(|t| Self::contains(t, ROOMS))
    }

    fn new_chat(model: &mut crate::model::Model) -> crate::model::Tab {
        let mut node = crate::layout::Node::block(
            model.fresh_id("p"),
            crate::layout::Content::Mod {
                name: ROOMS.into(),
                props: Value::Null,
            },
        );
        node.title = Some("Chat".into());
        crate::model::Tab::with_pane(&model.fresh_id("tb"), "Chat", node)
    }

    pub fn after_close(space: &mut crate::model::Space) {
        // A remaining chat now owns the Space title. With terminals alone,
        // keep the last chat link so its sidebar row still opens this Space.
        if space.tabs.iter().any(|t| Self::tab_key(t).is_some()) {
            Self::update_labels(space);
        }
    }

    fn update_labels(space: &mut crate::model::Space) {
        let count = space.tabs.iter().filter_map(Self::tab_key).count();
        if count == 0 {
            space.rest.remove("cerebroChat");
            space.rest.remove("cerebroTitle");
            return;
        }
        let default_name = space.rest.get("cerebroTitle").and_then(Value::as_str);
        let automatic = default_name == Some(space.name.as_str());
        // Preserve the original chat as the naming source across tab moves.
        let original = space.rest.get("cerebroChat").and_then(Value::as_str);
        let mut primary = None;
        for tab in &mut space.tabs {
            let Some(key) = Self::tab_key(tab).map(str::to_owned) else {
                continue;
            };
            let title = tab
                .rest
                .get("cerebroTitle")
                .and_then(Value::as_str)
                .unwrap_or("Chat")
                .to_owned();
            if primary.is_none() || original == Some(key.as_str()) {
                primary = Some((key, title.clone()));
            }
            // A custom tab name should survive grouping or separating chats.
            if tab
                .rest
                .get("cerebroLabel")
                .and_then(Value::as_str)
                .is_none_or(|name| name == tab.name)
            {
                tab.name = if count > 1 || !automatic {
                    title
                } else {
                    "Chat".into()
                };
                tab.rest
                    .insert("cerebroLabel".into(), Value::String(tab.name.clone()));
            }
        }
        if let Some((key, title)) = primary {
            if automatic {
                space.name = title.clone();
                space
                    .rest
                    .insert("cerebroTitle".into(), Value::String(title));
            }
            space.rest.insert("cerebroChat".into(), Value::String(key));
        }
    }

    pub fn draft(model: &mut crate::model::Model, startup: bool) -> String {
        let key = format!("draft/{}{}", model.fresh_id(""), model.fresh_id(""));
        let id = if startup
            && let Some(id) = model
                .spaces
                .iter()
                .flat_map(|s| &s.tabs)
                .find(|t| Self::tab_key(t).is_some_and(|k| k.starts_with("draft/")))
                .map(|t| t.id.clone())
        {
            id
        } else if startup
            && let Some(s) = model
                .spaces
                .iter()
                .find(|s| Self::is_launcher(s) && s.tabs.len() == 1)
        {
            s.tabs[0].id.clone()
        } else {
            let space = model.fresh_id("sp");
            let tab = Self::new_chat(model);
            let id = tab.id.clone();
            model.add_space_unshown(&space, "New conversation", "", tab);
            id
        };
        let s = model
            .spaces
            .iter_mut()
            .find(|s| s.tab(&id).is_some())
            .expect("created draft Space");
        let t = s
            .tabs
            .iter_mut()
            .find(|t| t.id == id)
            .expect("created draft tab");
        t.rest.insert("cerebroChat".into(), Value::String(key));
        t.rest.insert(
            "cerebroTitle".into(),
            Value::String("New conversation".into()),
        );
        s.name = "New conversation".into();
        s.rest
            .insert("cerebroTitle".into(), Value::String(s.name.clone()));
        Self::update_labels(s);
        id
    }

    pub fn draft_tab(model: &crate::model::Model, key: &str) -> Option<String> {
        model
            .spaces
            .iter()
            .filter(|s| s.machine.is_none())
            .flat_map(|s| &s.tabs)
            .find(|t| Self::tab_key(t) == Some(key))
            .map(|t| t.id.clone())
    }

    // The sidebar is the inbox. Only opened chats need a layout document.
    // Moving a tab keeps its ID, splits and terminal references intact.
    pub fn chat_tab(
        model: &mut crate::model::Model,
        target: &cerebro_matrix::SpaceTarget,
    ) -> Option<String> {
        use cerebro_matrix::{ChatPlacement, SpaceTarget};
        let launcher = model
            .spaces
            .iter()
            .find(|s| Self::is_launcher(s))
            .map(|s| s.id.clone());
        let (key, title, linked, placement) = match target {
            SpaceTarget::New | SpaceTarget::ImageDraft(_) => return Some(Self::draft(model, false)),
            SpaceTarget::Commands | SpaceTarget::Close(_) | SpaceTarget::RenameSpace { .. } => return None,
            SpaceTarget::Chat {
                key,
                title,
                linked_room,
                placement,
            } => (key, title, linked_room, placement),
            SpaceTarget::Find => {
                if let Some(id) = launcher {
                    return model
                        .space(&id)?
                        .tabs
                        .iter()
                        .find(|t| Self::contains(t, ROOMS))
                        .map(|t| t.id.clone());
                }
                let space = model.fresh_id("sp");
                let tab = Self::new_chat(model);
                let id = tab.id.clone();
                model.add_space_unshown(&space, "Find conversations", "", tab);
                return Some(id);
            }
            SpaceTarget::Other(_) | SpaceTarget::Launch { .. } => return None,
        };
        let find = |k: &str| {
            model
                .spaces
                .iter()
                .find(|s| Self::keys(s).contains(&k))
                .map(|s| s.id.clone())
        };
        let source = find(key).or_else(|| linked.as_deref().and_then(find));
        let destination = match placement {
            ChatPlacement::Draft(draft) => Some(find(draft)?),
            ChatPlacement::Existing | ChatPlacement::Picked => source.clone().or(launcher),
            ChatPlacement::In(id) => {
                let s = model.space(id)?;
                if s.machine.is_some() || Self::is_launcher(s) {
                    return None;
                }
                Some(id.clone())
            }
            ChatPlacement::Separate => None,
        };
        let owns = |tab: &crate::model::Tab| {
            Self::tab_key(tab).is_some_and(|k| {
                k == key
                    || Some(k) == linked.as_deref()
                    || matches!(placement, ChatPlacement::Draft(id) if k == id)
            })
        };
        let moved = if source != destination
            && let Some(from) = source.as_deref()
        {
            let tab = model.space(from)?.tabs.iter().find(|t| owns(t)).cloned();
            if let Some(tab) = &tab {
                model.remove_tab(&tab.id);
            }
            if let Some(s) = model.space_mut(from) {
                Self::update_labels(s);
            }
            tab
        } else {
            None
        };
        let id = if let Some(dst) = destination {
            let s = model.space(&dst)?;
            let start = Self::is_launcher(s);
            let existing = s
                .tabs
                .iter()
                .find(|t| owns(t) || (start && Self::contains(t, ROOMS)))
                .map(|t| t.id.clone());
            if start {
                let s = model.space_mut(&dst)?;
                s.name = title.clone();
                s.rest
                    .insert("cerebroTitle".into(), Value::String(title.clone()));
            }
            if let Some(id) = existing {
                id
            } else {
                let tab = moved.unwrap_or_else(|| Self::new_chat(model));
                let id = tab.id.clone();
                model.add_tab(&dst, tab).then_some(id)?
            }
        } else {
            let dst = model.fresh_id("sp");
            let tab = moved.unwrap_or_else(|| Self::new_chat(model));
            let id = tab.id.clone();
            model.add_space_unshown(&dst, title, "", tab);
            model
                .space_mut(&dst)?
                .rest
                .insert("cerebroTitle".into(), Value::String(title.clone()));
            id
        };
        let s = model.spaces.iter_mut().find(|s| s.tab(&id).is_some())?;
        let tab = s.tabs.iter_mut().find(|t| t.id == id)?;
        tab.rest
            .insert("cerebroChat".into(), Value::String(key.clone()));
        tab.rest
            .insert("cerebroTitle".into(), Value::String(title.clone()));
        Self::update_labels(s);
        Some(id)
    }

    fn sidebar_agent(
        model: &crate::model::Model,
        address: &str,
        space: &crate::model::Space,
        terminal: Option<&Value>,
    ) -> Option<cerebro_matrix::AgentActivity> {
        let agent = model.agents.get(address)?;
        // The first status snapshot after reconnect is not fresh activity.
        let changed_ms = terminal.and_then(|t| t["status_ms"].as_i64())
            .filter(|ms| *ms > 0)
            .unwrap_or_else(|| i64::try_from(agent.since).unwrap_or_default());
        Some(cerebro_matrix::AgentActivity {
            status: model.status(address)?,
            changed_ms,
            program: agent.app.clone().unwrap_or_default(),
            machine: space.machine.clone(),
        })
    }

    // Move the original tab as a unit. Its panes, IDs, terminal channels and
    // draft state stay intact. One Core document cannot own another host's tab.
    pub fn place_terminal(
        model: &mut crate::model::Model, pane: &str, placement: &cerebro_matrix::ChatPlacement,
    ) -> Option<String> {
        use cerebro_matrix::ChatPlacement::*;
        let src = model.space_of(pane)?;
        let tab = model.tab_of(pane)?;
        if model.address_of(pane).is_none() { return None; }
        match placement {
            Existing => return Some(tab.id.clone()),
            In(id) => {
                let dest = model.space(id)?;
                if dest.machine != src.machine || Self::is_launcher(dest)
                    || Self::keys(dest).iter().any(|k| k.starts_with("draft/")) { return None; }
                if src.id == *id { return Some(tab.id.clone()); }
            }
            Separate if src.tabs.len() > 1 => {}
            _ => return None,
        }
        let from = src.id.clone();
        let machine = src.machine.clone();
        let folder = src.folder.clone();
        let title = if tab.name.is_empty() { src.name.clone() } else { tab.name.clone() };
        let id = tab.id.clone();
        let moved = tab.clone();
        model.remove_tab(&id);
        if let Some(src) = model.space_mut(&from) { Self::update_labels(src); }
        if let In(destination) = placement {
            model.add_tab(destination, moved);
            Self::update_labels(model.space_mut(destination)?);
        } else {
            let destination = model.fresh_id("sp");
            model.add_space_unshown(&destination, &title, &folder, moved);
            model.space_mut(&destination)?.machine = machine;
        }
        Some(id)
    }

    pub fn sync_sidebar(
        &self,
        model: &crate::model::Model,
        home: &str,
        machines: Vec<String>,
        paired: &std::collections::HashMap<String, String>,
        native: &std::collections::HashMap<String, String>,
        live: &std::collections::HashMap<String, Value>,
        cx: &mut App,
    ) {
        let Some(sidebar) = &self.sidebar else { return };
        let mut extra = vec![];
        let mut activity = std::collections::HashMap::new();
        let mut aliases = std::collections::HashMap::new();
        // A shared folder or title is never enough to identify a running agent.
        let mut spaces = vec![];
        let mut active = None;
        for s in &model.spaces {
            if Self::is_launcher(s) {
                continue;
            }
            let mut keys: Vec<String> = Self::keys(s).into_iter().map(str::to_owned).collect();
            let name = model.space_name(s, home);
            let selected = model.active.as_ref() == Some(&s.id);
            let focus = s.active_tab().and_then(|tab| tab.focused_pane());
            if selected {
                active = s.active_tab().and_then(Self::tab_key).map(str::to_owned);
            }
            for tab in &s.tabs {
                let panes = tab.root.terminals();
                for pane in &panes {
                    let Some(address) = pane.terminal() else {continue};
                    // An auxiliary shell is part of the room, until it hosts an agent.
                    if !native.contains_key(&pane.id) && !paired.contains_key(&pane.id)
                        && model.agents.get(address).and_then(|a| a.app.as_ref()).is_none()
                        && let Some(room) = crate::window::room_shell::source_room(s, tab, &pane.id)
                    {
                        if selected && focus.as_ref() == Some(&pane.id) {
                            active = Self::tab_key(room).map(str::to_owned);
                        }
                        continue;
                    }
                    // A mirror supplies room metadata, never the live terminal's route.
                    let key = if !native.contains_key(&pane.id)
                        && !paired.contains_key(&pane.id)
                        && let Some(key) = self.links.chat(&pane.id, address)
                    {
                        key
                    } else {
                        let key = format!("terminal/{}", pane.id);
                        let terminal_name = live.get(address).and_then(|r| r["name"].as_str())
                            .filter(|n| !n.trim().is_empty());
                        let title = if panes.len() > 1 {
                            pane.title.clone().filter(|t| !t.is_empty())
                                .unwrap_or_else(|| terminal_name.unwrap_or(address).into())
                        } else if !tab.name.is_empty() && !matches!(tab.name.to_lowercase().as_str(),
                            "codex" | "claude" | "claude code" | "corteza" | "terminal") {
                            tab.name.clone()
                        } else if let Some(n) = terminal_name {
                            n.to_owned()
                        } else if !tab.name.is_empty() && s.tabs.len() == 1 {
                            tab.name.clone()
                        } else if s.tabs.len() == 1 {
                            name.clone()
                        } else {
                            format!("{name} · {}", crate::model::Model::tab_name(s,tab))
                        };
                        let identity = native.get(&pane.id).cloned().unwrap_or_else(|| {
                            let created = live.get(address).and_then(|v| v["created_ms"].as_u64());
                            format!("terminal/{address}/{}", created.unwrap_or_default())
                        });
                        extra.push((key.clone(), title, identity));
                        key
                    };
                    if let Some(room) = paired.get(&pane.id)
                        && paired.values().filter(|id| *id == room).count() == 1
                    {
                        aliases.insert(room.clone(), key.clone());
                    }
                    if let Some(saved) = native.get(&pane.id)
                        && *saved != key
                        && !model.spaces.iter().any(|space| Self::keys(space).contains(&saved.as_str()))
                    {
                        if selected && focus.as_ref() == Some(&pane.id) {
                            aliases.insert(saved.clone(), key.clone());
                        } else {
                            aliases.entry(saved.clone()).or_insert_with(|| key.clone());
                        }
                    }
                    if let Some(report) = Self::sidebar_agent(model, address, s, live.get(address)) {
                        activity.insert(key.clone(), report);
                    }
                    if selected && focus.as_ref() == Some(&pane.id) { active = Some(key.clone()); }
                    if !keys.contains(&key) { keys.push(key); }
                }
            }
            spaces.push(cerebro_matrix::ChatSpace {
                id: s.id.clone(), name, keys, active: selected, machine: s.machine.clone(),
            });
        }
        let visible = model.active_space().filter(|s| s.machine.is_none())
            .and_then(|s| s.active_tab()).filter(|t| Self::contains(t, ROOMS))
            .map(|t| Self::tab_key(t).map(str::to_owned));
        sidebar.update(cx, |list, cx| {
            list.sync_spaces(active, extra, activity, aliases, spaces, machines, visible, cx)
        });
    }
    pub fn publish_name(
        &self,
        core_id: &Value,
        live: &std::collections::HashMap<String, Value>,
        model: &crate::model::Model,
        cx: &mut App,
    ) {
        let Some(picker) = &self.local else { return };
        let name = self.native.as_ref().and_then(|s| {
            let binding = s.terminal.as_ref()?;
            let record = live.get(&binding.address)?;
            if core_id != &binding.core_id || !binding.accepts(record) {
                return None;
            }
            let pane = model.pane_of(&binding.address)?;
            let tab = model.tab_of(&pane)?;
            [Some(tab.name.as_str()), record["title"].as_str()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|v| {
                    !v.is_empty()
                        && !v.eq_ignore_ascii_case(&s.provider)
                        && !v.contains(&binding.native_session)
                        && !v.chars().any(char::is_control)
                })
                .map(|v| (s.id.clone(), v.to_owned()))
        });
        cerebro_matrix::workspace_name(picker, name, cx);
    }
    pub fn owns(name: &str) -> bool {
        matches!(name, ROOMS | NATIVE | LOCAL)
    }

    pub fn view(&self, name: &str, props: &Value) -> Option<AnyView> {
        match name {
            ROOMS => self.local.clone().or_else(|| Some(self.rooms.clone())),
            LOCAL => self.local.clone(),
            NATIVE => self
                .native
                .as_ref()
                .filter(|row| props.as_str() == Some(&row.id))
                .map(|row| row.view.clone()),
            _ => None,
        }
    }

    pub fn terminal_chat(&self, core_id: &Value, record: &Value) -> Option<AnyView> {
        let session = self.native.as_ref()?;
        let binding = session.terminal.as_ref()?;
        (core_id == &binding.core_id && binding.accepts(record)).then(|| session.view.clone())
    }

    pub fn expects_address(&self, address: &str) -> bool {
        self.native
            .as_ref()
            .and_then(|s| s.terminal.as_ref())
            .is_some_and(|b| b.address == address)
    }
    pub fn live_terminal(
        &self,
        session: &cerebro_matrix::NativeSession,
        core_id: &Value,
        live: &std::collections::HashMap<String, Value>,
    ) -> Option<String> {
        let native = self.native.as_ref()?;
        let b = native.terminal.as_ref()?;
        (session.machine.is_none()
            && native.id == session.id
            && native.provider == session.provider
            && b.native_session == session.native_id
            && core_id == &b.core_id
            && b.accepts(live.get(&b.address)?))
        .then(|| b.address.clone())
    }

    pub fn open_initial(&self, model: &mut crate::model::Model) {
        self.migrate_home(model);
        if self.local.is_some() && self.native.is_none() {
            let tab = Self::draft(model, true);
            model.select_tab(&tab);
        }
    }

    fn migrate_home(&self, model: &mut crate::model::Model) {
        use crate::{
            layout::{Content, Node},
            model::Tab,
        };
        let existing = self
            .native
            .as_ref()
            .and_then(|s| s.terminal.as_ref())
            .and_then(|b| model.pane_of(&b.address));
        if existing.is_none()
            && let Some(s) = &self.native
            && !model
                .spaces
                .iter()
                .flat_map(|s| &s.tabs)
                .any(|t| Self::contains(t, NATIVE))
        {
            let space = model.fresh_id("sp");
            let tab = model.fresh_id("tb");
            let node = Node::block(
                model.fresh_id("p"),
                Content::Mod {
                    name: NATIVE.into(),
                    props: Value::String(s.id.clone()),
                },
            );
            model.add_space_unshown(&space, &s.title, "", Tab::with_pane(&tab, "Chat", node));
        }
        if !model
            .spaces
            .iter()
            .any(|s| !Self::keys(s).is_empty() || Self::is_launcher(s))
        {
            Self::chat_tab(model, &cerebro_matrix::SpaceTarget::Find);
        }
        let Some(space) = model.spaces.iter_mut().find(|s| Self::is_launcher(s)) else {
            return;
        };
        let Some(home) = space.tabs.iter_mut().find(|t| Self::contains(t, ROOMS)) else {
            return;
        };
        if matches!(home.name.as_str(), "Matrix" | "Conversations") {
            home.name = "Chat".into();
        }
        for id in home
            .root
            .walk()
            .into_iter()
            .filter(|n| matches!(n.content(),Some(Content::Mod { name, .. }) if name == ROOMS))
            .map(|n| n.id.clone())
            .collect::<Vec<_>>()
        {
            if let Some(node) = home.root.find_mut(&id)
                && matches!(node.title.as_deref(), Some("Matrix" | "Conversations"))
            {
                node.title = Some("Chat".into());
            }
        }
        let home_id = home.id.clone();
        // Migrate only the old, single-pane launcher. Preserve user-created split tabs and terminals.
        let launchers: Vec<_> = space
            .tabs
            .iter()
            .filter(|t| t.root.panes().len() == 1 && Self::contains(t, LOCAL))
            .map(|t| t.id.clone())
            .collect();
        if space
            .active
            .as_ref()
            .is_some_and(|id| launchers.contains(id))
        {
            space.active = Some(home_id);
        }
        for tab in launchers {
            model.remove_tab(&tab);
        }
    }
}

/// A window can open either conversation source before a terminal service is available.
struct ChatOnly {
    rooms: AnyView,
    native: AnyView,
    title: String,
    showing_native: bool,
    sidebar: Option<gpui::Entity<cerebro_matrix::ConversationSidebar>>,
}

impl Render for ChatOnly {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        if let Some(sidebar) = &self.sidebar {
            let wide = window.viewport_size().width >= gpui::px(720.);
            return gpui::div()
                .size_full()
                .flex()
                .flex_col()
                .when(!wide, |v| {
                    v.child(
                        gpui::div()
                            .id("show-conversations")
                            .p_2()
                            .cursor_pointer()
                            .child(if self.showing_native {
                                "Conversations"
                            } else {
                                "Back to chat"
                            })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.showing_native = !app.showing_native;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    gpui::div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when(wide || !self.showing_native, |d| {
                            d.child(
                                gpui::div()
                                    .w(if wide {
                                        gpui::px(260.)
                                    } else {
                                        window.viewport_size().width
                                    })
                                    .h_full()
                                    .child(sidebar.clone()),
                            )
                        })
                        .when(wide || self.showing_native, |d| {
                            d.child(gpui::div().flex_1().min_w_0().child(self.native.clone()))
                        }),
                );
        }
        let mut tabs = gpui::div().flex().gap_2().px_2();
        for (native, title) in [(true, self.title.clone()), (false, "Matrix".into())] {
            tabs = tabs.child(
                gpui::div()
                    .id(if native { "session" } else { "rooms" })
                    .cursor_pointer()
                    .p_2()
                    .child(title)
                    .when(native == self.showing_native, |tab| {
                        tab.font_weight(gpui::FontWeight::BOLD)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.showing_native = native;
                        cx.notify();
                    })),
            );
        }
        gpui::div()
            .flex()
            .flex_col()
            .size_full()
            .bg(gpui::rgb(0xf5f5f5))
            .child(tabs)
            .child(
                gpui::div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when_some(
                        self.sidebar
                            .as_ref()
                            .filter(|_| window.viewport_size().width >= gpui::px(720.)),
                        |body, sidebar| body.child(sidebar.clone()),
                    )
                    .child(
                        gpui::div()
                            .flex_1()
                            .min_w_0()
                            .child(if self.showing_native {
                                self.native.clone()
                            } else {
                                self.rooms.clone()
                            }),
                    ),
            )
    }
}

#[derive(Deserialize)]
struct Native {
    session: cerebro_matrix::NativeSession,
    terminal: Option<Binding>,
}

fn fixture<T: serde::de::DeserializeOwned>(var: &str) -> Option<T> {
    let path = std::env::var_os(var)?;
    match std::fs::read(path)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
    {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!("{var}: {error}");
            None
        }
    }
}

pub fn open(
    core: Option<Arc<Core>>,
    preview: bool,
    requests: async_channel::Receiver<crate::mods::Request>,
    cx: &mut App,
) {
    let binding: Option<Binding> = fixture("CEREBRO_LAB_BINDING");
    let native: Option<Native> = fixture("CEREBRO_LAB_NATIVE");
    cx.open_window(crate::main_window_options(true, cx), |window, cx| {
        let terminal = binding.as_ref().and_then(|b| {
            let room = b.matrix.as_ref()?;
            if preview != (room.device == "PREVIEW") {
                return None;
            }
            Some((room.clone(), terminal_factory(core.as_ref()?, b)?))
        });
        let start_matrix = preview || cerebro_matrix::has_matrix_account();
        let rooms = cerebro_matrix::chat_view(preview, start_matrix, terminal, window, cx);
        let native = native.filter(|n| n.session.valid()).map(|n| {
            let terminal = n.terminal.filter(|b| {
                b.native_session == n.session.native_id
                    && core
                        .as_ref()
                        .is_some_and(|c| c.hello["core"]["id"] == b.core_id)
            });
            let term = terminal
                .as_ref()
                .and_then(|b| terminal_factory(core.as_ref()?, b));
            SessionPane {
                provider: n.session.provider.clone(),
                id: n.session.id.clone(),
                title: n.session.title.clone(),
                terminal,
                view: cerebro_matrix::native_view(n.session, term, window, cx),
            }
        });
        let helper = std::env::var_os("CEREBRO_SESSION_HELPER")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|app| Some(app.parent()?.join("cerebelo")))
                    .filter(|path| path.is_file())
            });
        let local = helper.filter(|path| path.is_absolute()).map(|path| {
            cerebro_matrix::session_picker(path, rooms.clone(), start_matrix, window, cx)
        });
        let view = if let Some(core) = core {
            cx.new(|cx| {
                let mut app = crate::window::AppWindow::new(core, requests, window, cx);
                let owner = cx.weak_entity();
                let settings_owner = owner.clone();
                let handle = window.window_handle();
                let terminal_owner = owner.clone();
                cerebro_matrix::set_terminal_route(
                    Rc::new(move |session, cx| {
                        let _ = handle.update(cx, |_, w, cx| {
                            terminal_owner.update(cx, |app: &mut crate::window::AppWindow, cx| {
                                app.open_conversation_terminal(session, w, cx)
                            })
                        });
                    }),
                    cx,
                );
                cerebro_matrix::set_settings_route(
                    Rc::new(move |section, cx| {
                        let _ = handle.update(cx, |_, w, cx| {
                            settings_owner.update(cx, |app: &mut crate::window::AppWindow, cx| {
                                app.conversation_settings(&section, w, cx)
                            })
                        });
                    }),
                    cx,
                );
                let sidebar = local.as_ref().and_then(|picker| {
                    cerebro_matrix::ConversationSidebar::new(
                        picker,
                        window,
                        Rc::new(move |target, w, cx| {
                            let _ = owner.update(cx, |app: &mut crate::window::AppWindow, cx| {
                                app.reveal_conversation_tab(target, w, cx)
                            });
                        }),
                        cx,
                    )
                });
                app.chats = Some(WorkspaceChats {
                    links: TerminalLinks::default(),
                    rooms,
                    native,
                    local,
                    sidebar,
                    settings_panel: None,
                    settings_section: "look".into(),
                });
                app
            })
            .into()
        } else if let Some(session) = native {
            cx.new(|_| ChatOnly {
                rooms,
                native: session.view,
                title: session.title,
                showing_native: true,
                sidebar: None,
            })
            .into()
        } else if let Some(local) = local {
            cx.new(|cx| {
                let owner = cx.weak_entity();
                let sidebar = cerebro_matrix::ConversationSidebar::new(
                    &local,
                    window,
                    Rc::new(move |_, _, cx| {
                        let _ = owner.update(cx, |app: &mut ChatOnly, cx| {
                            app.showing_native = true;
                            cx.notify();
                        });
                    }),
                    cx,
                );
                ChatOnly {
                    rooms,
                    native: local,
                    title: "Conversations".into(),
                    showing_native: !preview,
                    sidebar,
                }
            })
            .into()
        } else {
            rooms
        };
        cx.new(|cx| gpui_base::Root::new(view, window, cx))
    })
    .expect("cannot open the Cerebro window");
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.activate(true);
}

pub struct Assets(pub herdr_shell::AppAssets);
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Ok(Some(bytes)) = cerebro_matrix::AllAssets.load(path) {
            return Ok(Some(bytes));
        }
        self.0.load(path)
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut values = cerebro_matrix::AllAssets.list(path)?;
        if let Ok(extra) = self.0.list(path) {
            values.extend(extra);
        }
        values.sort();
        values.dedup();
        Ok(values)
    }
    fn image_resource(&self, resource: &gpui::Resource) -> gpui::Resource {
        if matches!(resource, gpui::Resource::Embedded(path) if path.starts_with("icons/")) {
            resource.clone()
        } else {
            self.0.image_resource(resource)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reopening_a_terminal_keeps_its_reported_activity_time() {
        use crate::model::{Model, Tab};
        let mut model = Model::default();
        model.add_space("one", "First", "", Tab::new("a", "A", "p1", "test/t1"));
        model.set_word("test/t1", Some("idle".into()), Some("codex".into()), false);
        let space = model.space("one").unwrap();
        let status = json!({"status_ms": 1770000000000_i64});
        let row = WorkspaceChats::sidebar_agent(&model, "test/t1", space, Some(&status)).unwrap();
        assert_eq!(row.changed_ms, 1770000000000);
        let fallback = WorkspaceChats::sidebar_agent(&model, "test/t1", space, None).unwrap();
        assert_eq!(fallback.changed_ms as u64, model.agents["test/t1"].since);
    }

    #[test]
    fn portable_chat_icons_are_compiled_into_the_binary() {
        for name in ["heart-plus", "corner-up-left", "ellipsis", "copy", "square-pen"] {
            let path = format!("icons/{name}.svg");
            let bytes = cerebro_matrix::AllAssets.load(&path).expect("load icon");
            assert!(
                matches!(bytes, Some(Cow::Borrowed(data)) if !data.is_empty()),
                "{path} must load without the build machine's filesystem",
            );
        }
    }

    fn chat(
        key: &str,
        title: &str,
        placement: cerebro_matrix::ChatPlacement,
    ) -> cerebro_matrix::SpaceTarget {
        cerebro_matrix::SpaceTarget::Chat {
            key: key.into(),
            title: title.into(),
            linked_room: None,
            placement,
        }
    }

    #[test]
    fn terminal_shortcuts_are_specific_to_the_pane_and_address() {
        use crate::model::{Model, Tab};
        let mut model = Model::default();
        model.add_space_unshown("s", "Shell", "", Tab::new("t", "", "p", "old"));
        let mut links = TerminalLinks::default();
        links.pair("a".into(), "p".into(), "old".into());
        assert_eq!(links.terminal("a", &model).as_deref(), Some("p"));
        assert_eq!(links.chat("p", "old").as_deref(), Some("a"));
        assert_eq!(links.chat("p", "replacement"), None);
        links.pair("b".into(), "p".into(), "old".into());
        assert!(links.terminal("a", &model).is_none());
        assert_eq!(links.chat("p", "old").as_deref(), Some("b"));
        model.remove_tab("t");
        assert!(links.terminal("b", &model).is_none());
    }

    #[test]
    fn picking_from_terminal_adds_chat_to_the_original_space_only() {
        use crate::model::{Model, Tab};
        use cerebro_matrix::{ChatPlacement, SpaceTarget};
        let mut model = Model::default();
        model.add_space_unshown("s", "Shell", "", Tab::new("t", "", "p", "term"));
        let find = WorkspaceChats::chat_tab(&mut model, &SpaceTarget::Find).unwrap();
        assert!(model.select_tab(&find));
        let mut links = TerminalLinks::default();
        links.choose(find, "p".into(), "term".into());
        let mut target = chat("native//a", "Design", ChatPlacement::Picked);
        links.finish_choice(&mut model, &mut target);
        let view = WorkspaceChats::chat_tab(&mut model, &target).unwrap();
        assert_eq!(model.spaces.len(), 1);
        assert_eq!(model.space_of(&view).unwrap().id, "s");
        assert_eq!(links.terminal("native//a", &model).as_deref(), Some("p"));
    }

    #[test]
    fn startup_reuses_the_blank_space_and_first_send_keeps_its_tabs() {
        use crate::model::{Model, Tab};
        let mut model = Model::default();
        let first = WorkspaceChats::draft(&mut model, true);
        assert_eq!(WorkspaceChats::draft(&mut model, true), first);
        let id = model.space_of(&first).unwrap().id.clone();
        let draft = WorkspaceChats::tab_key(model.tab(&first).unwrap())
            .unwrap()
            .to_owned();
        let request = draft.strip_prefix("draft/").unwrap();
        assert_eq!(request.len(), 64);
        assert!(request.bytes().all(|b| b.is_ascii_hexdigit()));
        model.add_tab(&id, Tab::new("t", "Notes", "p", "term"));
        let second = WorkspaceChats::draft(&mut model, false);
        assert_ne!(first, second);
        let prompt = chat(
            "matrix/owner/abc",
            "Design",
            cerebro_matrix::ChatPlacement::Draft(draft),
        );
        assert_eq!(
            WorkspaceChats::chat_tab(&mut model, &prompt),
            Some(first.clone())
        );
        assert_eq!(model.space(&id).unwrap().tabs.len(), 2);
        assert_eq!(model.space(&id).unwrap().name, "Design");
        assert_eq!(model.space_of("t").unwrap().id, id);
        assert_eq!(model.spaces.len(), 2);
        assert_eq!(WorkspaceChats::chat_tab(&mut model, &prompt), None);
        assert_eq!(WorkspaceChats::draft(&mut model, true), second);
    }

    #[test]
    fn closing_a_grouped_chat_keeps_the_other_chat_and_its_terminal() {
        use crate::model::{Model, Tab};
        use cerebro_matrix::ChatPlacement::*;
        let mut model = Model::default();
        let a = chat("matrix/owner/a", "Design", Existing);
        let first = WorkspaceChats::chat_tab(&mut model, &a).unwrap();
        let space = model.space_of(&first).unwrap().id.clone();
        let second = WorkspaceChats::chat_tab(
            &mut model,
            &chat("native/host/b", "Review", In(space.clone())),
        )
        .unwrap();
        assert!(model.move_tab(&second, 1));
        WorkspaceChats::update_labels(model.space_mut(&space).unwrap());
        assert_eq!(model.space(&space).unwrap().name, "Design");
        model.add_tab(&space, Tab::new("notes", "Notes", "pane", "terminal"));
        model.remove_tab(&first);
        WorkspaceChats::after_close(model.space_mut(&space).unwrap());
        assert_eq!(model.space(&space).unwrap().name, "Review");
        assert_eq!(model.tab(&second).unwrap().name, "Chat");
        model.remove_tab(&second);
        WorkspaceChats::after_close(model.space_mut(&space).unwrap());
        let b = chat("native/host/b", "Review", Existing);
        let reopened = WorkspaceChats::chat_tab(&mut model, &b).unwrap();
        assert_eq!(model.space_of(&reopened).unwrap().id, space);
        assert_eq!(model.space_of("notes").unwrap().id, space);
        assert_eq!(model.spaces.len(), 1);
    }

    #[test]
    fn moving_a_live_tab_keeps_its_pane_and_rejects_a_different_host() {
        use crate::model::{Model, Tab};
        use cerebro_matrix::ChatPlacement::*;
        let mut m = Model::default();
        m.add_space("one","First","",Tab::new("a","A","p1","test/t1"));
        m.add_space("two","Second","",Tab::new("b","B","p2","test/t2"));
        m.space_mut("one").unwrap().machine = Some("test".into());
        let dest = In("two".into());
        assert_eq!(WorkspaceChats::place_terminal(&mut m,"p1",&dest),None);
        assert_eq!(m.spaces.len(),2);
        m.space_mut("two").unwrap().machine = Some("test".into());
        assert_eq!(WorkspaceChats::place_terminal(&mut m,"p1",&dest).as_deref(),Some("a"));
        assert_eq!(m.spaces.len(),1);
        assert_eq!(m.space_of("p1").unwrap().id,"two");
        assert_eq!(WorkspaceChats::place_terminal(&mut m,"p1",&Separate).as_deref(),Some("a"));
        assert_eq!(m.spaces.len(),2);
        assert_eq!(m.space_of("p1").unwrap().machine.as_deref(),Some("test"));
        assert_eq!(m.address_of("p1").as_deref(),Some("test/t1"));
        assert_eq!(m.all_addresses().len(),2);
    }

    #[test]
    fn grouping_and_separating_preserve_chat_and_terminal_identity() {
        use crate::model::{Model, Tab};
        use cerebro_matrix::{ChatPlacement::*, SpaceTarget};
        let mut m = Model::default();
        let starter = WorkspaceChats::chat_tab(&mut m, &SpaceTarget::Find).unwrap();
        let a = chat("matrix/alice/one", "Design", Existing);
        let b = chat("native/host/b", "Review", Existing);
        let one = WorkspaceChats::chat_tab(&mut m, &a).unwrap();
        let first = m.spaces[0].id.clone();
        assert_eq!(starter, one);
        m.add_tab(&first, Tab::new("notes", "Notes", "pane", "terminal"));
        let two = WorkspaceChats::chat_tab(&mut m, &b).unwrap();
        assert_eq!(m.spaces.len(), 2);
        let together = chat("native/host/b", "Review", In(first.clone()));
        assert_eq!(WorkspaceChats::chat_tab(&mut m, &together).unwrap(), two);
        assert_eq!(m.spaces.len(), 1);
        assert_eq!(m.tab(&one).unwrap().name, "Design");
        assert_eq!(m.tab(&two).unwrap().name, "Review");
        assert!(m.select_tab(&two));
        let doc = crate::mirror::Document::capture(&m, None);
        let mut restored = Model::default();
        doc.replace(&mut restored, None);
        assert_eq!(WorkspaceChats::chat_tab(&mut restored, &a).unwrap(), one);
        assert_eq!(WorkspaceChats::chat_tab(&mut restored, &b).unwrap(), two);
        assert_eq!(restored.spaces.len(), 1);
        let separate = chat("native/host/b", "Review", Separate);
        assert_eq!(
            WorkspaceChats::chat_tab(&mut restored, &separate).unwrap(),
            two
        );
        assert_eq!(restored.spaces.len(), 2);
        assert_eq!(restored.space(&first).unwrap().tabs.len(), 2);
        assert_eq!(restored.tab(&one).unwrap().name, "Chat");
        assert_eq!(restored.address_of("pane").as_deref(), Some("terminal"));
        restored.remove_tab(&one);
        WorkspaceChats::chat_tab(&mut restored, &a).unwrap();
        assert_eq!(restored.spaces.len(), 2);
        assert_eq!(restored.space(&first).unwrap().tabs.len(), 2);
    }

    #[test]
    fn repeated_titles_do_not_merge_and_invalid_moves_leave_layout_unchanged() {
        use crate::model::Model;
        use cerebro_matrix::ChatPlacement::*;
        let mut m = Model::default();
        for key in [
            "matrix/a/room",
            "matrix/b/room",
            "native/x/id",
            "native/y/id",
        ] {
            WorkspaceChats::chat_tab(&mut m, &chat(key, "Same title", Existing)).unwrap();
        }
        assert_eq!(m.spaces.len(), 4);
        let before = crate::mirror::Document::capture(&m, None);
        assert!(
            WorkspaceChats::chat_tab(
                &mut m,
                &chat("native/x/id", "Same title", In("missing".into()))
            )
            .is_none()
        );
        assert_eq!(crate::mirror::Document::capture(&m, None), before);
    }

    #[test]
    fn guarded_attach_checks_the_returned_terminal_and_native_session() {
        let binding: Binding = serde_json::from_value(json!({
            "matrix":{"owner":"@reader:example.org","device":"LOCAL","room":"!one:example.org","root":"$root"},
            "address":"t3","created_ms":1234,"pid":345,"core_id":"test-core","native_session":"native-one"
        })).unwrap();
        let record = json!({"state":"live","address":"t3","created_ms":1234,"pid":345,
            "labels":{"cerebro.owner":"@reader:example.org","cerebro.device":"LOCAL",
              "cerebro.room":"!one:example.org","cerebro.thread":"$root","cerebro.native":"native-one"}});
        assert!(binding.accepts(&record));
        for (path, val) in [
            ("/labels/cerebro.native", json!("another-session")),
            ("/labels/cerebro.thread", Value::Null),
            ("/labels/cerebro.device", json!("other")),
            ("/address", json!("t4")),
            ("/created_ms", json!(1235)),
            ("/pid", json!(346)),
            ("/state", json!("finished")),
        ] {
            let mut different = record.clone();
            *different.pointer_mut(path).unwrap() = val;
            assert!(!binding.accepts(&different), "{path}");
        }
    }
}
