//! On-demand discovery through the local operator's session helper.
use crate::saved_chats::{self, SavedChat, SharedRoom};
mod details;
mod mirroring;
pub use details::{AgentAction, ChatDetails, Mirror};
mod panel;
mod rows;
pub use rows::AgentActivity;
use crate::ui::native::{helper_command, valid_alias};
use crate::{NativeSession, chat_focus, native_view};
use gpui_kit::component::{
    ActiveTheme, Disableable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    menu::{ContextMenuExt, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use panel::{Facts, Panel};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Catalog {
    version: u32,
    sessions: Vec<Row>,
    truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::{Catalog, Path};

    #[test]
    fn catalog_preserves_provider_identity_and_last_message_time() {
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "version": 1, "truncated": true, "sessions": [{
                "id": "a".repeat(64), "kind": "claude", "native_id": "thread-1",
                "title": "Preview at startup", "label": "Truncated first sentence",
                "history_available": true, "last_message_at": 12, "last_activity": 48
            }]
        }))
        .unwrap();
        let mut row = catalog.sessions.into_iter().next().unwrap();
        let helper = Path::new("/opt/cerebelo");
        let session = row.session(helper).unwrap();
        assert_eq!(
            (
                session.title.as_str(),
                session.provider.as_str(),
                session.native_id.as_str()
            ),
            ("Preview at startup", "claude", "thread-1")
        );
        assert_eq!(row.time(), 12000);
        row.history_available = false;
        assert!(row.session(helper).is_none());
        row.history_available = true;
        row.native_id = None;
        assert!(row.session(helper).is_none());
    }

    #[test]
    fn placeholder_id_is_not_a_display_name() {
        let row: super::Row = serde_json::from_value(serde_json::json!({
            "id":"a".repeat(64),"kind":"claude","native_id":"synthetic",
            "label":"Claude conversation 123abc456def"
        }))
        .unwrap();
        assert_eq!(row.title(), "Untitled Claude chat");
    }

    #[test]
    fn ssh_destinations_are_single_aliases_and_text_stays_off_the_command_line() {
        let helper = Path::new("/opt/cerebelo");
        let words = ["send", "a123"];
        for invalid in ["-p22", "host\nother", "host -t", "a;b"] {
            assert!(super::helper_command(helper, Some(invalid), &words).is_err());
        }
        let cmd = super::helper_command(helper, Some("user@laptop"), &words).unwrap();
        assert_eq!(cmd.get_program(), "ssh");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args[args.len() - 2], "user@laptop");
        assert!(
            args.last()
                .unwrap()
                .to_string_lossy()
                .ends_with(" sessions send a123")
        );
        assert!(super::helper_command(helper, Some("laptop"), &["send", "x;touch"]).is_err());
    }
}

#[derive(Clone, Deserialize)]
struct Row {
    id: String,
    kind: String,
    native_id: Option<String>,
    title: Option<String>,
    label: String,
    #[serde(default)]
    history_available: bool,
    last_message_at: Option<f64>,
    last_activity: Option<f64>,
}

impl Row {
    fn title(&self) -> String {
        for s in [self.title.as_deref(), Some(self.label.as_str())]
            .into_iter()
            .flatten()
        {
            let s = s.trim();
            let fallback = [
                "Claude conversation ",
                "Codex conversation ",
                "Corteza conversation ",
            ]
            .iter()
            .any(|p| {
                s.strip_prefix(p).is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                })
            });
            if !fallback && !s.is_empty() && Some(s) != self.native_id.as_deref() && s != self.id {
                return s.into();
            }
        }
        let source = match self.kind.as_str() {
            "claude" => "Claude",
            "codex" => "Codex",
            "corteza" => "Corteza",
            other => other,
        };
        format!("Untitled {source} chat")
    }

    fn time(&self) -> i64 {
        (self
            .last_message_at
            .or(self.last_activity)
            .unwrap_or_default()
            * 1000.) as i64
    }

    fn session(&self, helper: &Path) -> Option<NativeSession> {
        let session = NativeSession {
            id: self.id.clone(),
            provider: self.kind.clone(),
            title: self.title().to_owned(),
            native_id: self.native_id.clone()?,
            helper: helper.to_owned(),
            machine: None,
        };
        (self.history_available && session.valid()).then_some(session)
    }
}

fn read_catalog(
    helper: &Path,
    machine: Option<&str>,
    kind: &str,
    page: u32,
) -> Result<Catalog, String> {
    let page_text = page.to_string();
    let output = helper_command(helper, machine, &["browse", kind, &page_text])?
        .output()
        .map_err(|e| format!("Couldn't start Cerebelo Host: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn’t load {kind} chats on {}. {}",
            machine.unwrap_or("this computer"),
            if output.status.code() == Some(255) {
                "Check that this SSH alias works with your existing key and host verification."
            } else {
                "Install the updated preview session helper on the selected machine."
            }
        ));
    }
    let catalog: Catalog = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    if catalog.version != 1 {
        return Err("This version of the session catalog is unsupported.".into());
    }
    Ok(catalog)
}

pub struct SessionPicker {
    pub(crate) caption_inset: Pixels,
    helper: PathBuf,
    rows: Vec<Row>,
    search: Entity<InputState>,
    host_input: Entity<InputState>,
    rooms: AnyView,
    matrix_signed_in: bool,
    source: Option<&'static str>,
    machine: Option<String>,
    generation: u64,
    workspace_name: Option<(String, String)>,
    _search_changes: Subscription,
    page: Option<u32>,
    more: bool,
    loading: bool,
    error: Option<String>,
    chats: std::rc::Rc<std::cell::RefCell<HashMap<String, AnyView>>>,
    installed: bool,
    current: Option<AnyView>,
    opened: Vec<SavedChat>,
    opening: bool,
    checked: HashMap<(String, Option<String>, String), std::time::Instant>,
    previews: HashMap<(Option<String>, String), (String, i64)>,
    refreshing: bool,
    finding: bool,
    from_terminal: bool,
    details: Option<String>,
    sidebar: Option<WeakEntity<ConversationSidebar>>,
    // A single Matrix client and cached native views serve all workspace tabs.
    // Only the selected Space may change the visible conversation.
    reveal: Option<RevealChatTab>,
    bound: Option<String>,
    pending: bool,
    drafts: HashMap<String, Entity<crate::draft::Draft>>,
    pub(crate) image_draft: Option<(String, String)>,
    machines: Vec<String>,
    _rooms_changes: Option<Subscription>,
}

#[derive(Clone)]
struct Conversation {
    space: Option<String>,
    activity: Option<AgentActivity>,
    facts: Facts,
    title: String,
    time: i64,
    pinned: bool,
    owner: String,
    room: Option<String>,
    session: Option<NativeSession>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceTarget {
    ImageDraft(String),
    New,
    Commands,
    RenameSpace { id: String, name: String },
    Close(String),
    Chat {
        key: String,
        title: String,
        linked_room: Option<String>,
        placement: ChatPlacement,
    },
    Other(String),
    Launch {
        draft: String,
        program: String,
        machine: String,
        folder: String,
        message: String,
    },
    Find,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatPlacement {
    Existing,
    Picked,
    Draft(String),
    In(String),
    Separate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSpace {
    pub id: String,
    pub name: String,
    pub keys: Vec<String>,
    pub machine: Option<String>,
    pub active: bool,
}

impl Conversation {
    fn room_key(&self) -> Option<String> {
        self.room
            .as_ref()
            .map(|id| format!("matrix/{}/{id}", self.owner))
    }

    fn key(&self) -> String {
        if let Some(space) = &self.space {
            return space.clone();
        }
        match &self.session {
            Some(s) => s.chat_key(),
            None => self.room_key().expect("a room or a saved session"),
        }
    }

    fn matches(&self, key: &str) -> bool {
        self.key() == key || self.room_key().as_deref() == Some(key)
    }

    fn target(&self) -> SpaceTarget {
        if let Some(id) = &self.space {
            return SpaceTarget::Other(id.clone());
        }
        self.placed(ChatPlacement::Existing)
    }

    fn placed(&self, placement: ChatPlacement) -> SpaceTarget {
        SpaceTarget::Chat {
            placement,
            key: self.key(),
            title: self.title.clone(),
            linked_room: self.session.as_ref().and_then(|_| self.room_key()),
        }
    }
}

pub type RevealChatTab = std::rc::Rc<dyn Fn(SpaceTarget, &mut Window, &mut App)>;
pub struct TerminalRoute(std::rc::Rc<dyn Fn(NativeSession, &mut App)>);
impl Global for TerminalRoute {}
pub fn set_terminal_route(route: std::rc::Rc<dyn Fn(NativeSession, &mut App)>, cx: &mut App) {
    cx.set_global(TerminalRoute(route));
}

fn switch_bar(inset: Pixels, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .items_center()
        .justify_between()
        .px_3()
        .when(inset > px(0.), |bar| bar.pr(inset + px(4.)).min_h(px(48.)))
        .py_1()
        .gap_2()
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
        .border_b_1()
        .border_color(cx.theme().border)
}

fn switch_button(id: &'static str, label: &'static str, active: bool) -> Button {
    let button = Button::new(id).label(label).accessibility_label(label);
    if active {
        button.primary()
    } else {
        button.ghost()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PaneView { Chat, Terminal, Matrix }

pub fn session_helper(picker: &AnyView, cx: &App) -> Option<PathBuf> {
    Some(picker.clone().downcast::<SessionPicker>().ok()?.read(cx).helper.clone())
}

impl NativeSession {
    /// Read the host's recorded mapping. This operation never creates a mirror.
    pub fn linked_room(&self, owner: &str) -> Option<String> {
        if !self.valid() || owner.is_empty() { return None; }
        let value = self.call(&["chat-binding", &self.id], None).ok()?;
        bound_room(&value, &self.id, owner)
    }
}

fn bound_room(value: &serde_json::Value, id: &str, owner: &str) -> Option<String> {
    let room = value["room"].as_str()?;
    (value["status"] == "bound" && value["id"] == id && value["owner"] == owner
        && room.starts_with('!') && room.len() > 1 && value["root"].is_null())
        .then(|| room.to_owned())
}

#[cfg(test)]
mod link_tests {
    use super::bound_room;
    #[test]
    fn links_require_the_requested_session_owner_and_room_scope() {
        let link = serde_json::json!({"status":"bound","owner":"@me:test","id":"123","room":"!a:test"});
        assert_eq!(bound_room(&link,"123","@me:test").as_deref(), Some("!a:test"));
        assert!(bound_room(&link,"456","@me:test").is_none());
        assert!(bound_room(&link,"123","@other:test").is_none());
        for (key, value) in [("root","$thread"),("status","missing"),("room","")] {
            let mut other = link.clone();
            other[key] = value.into();
            assert!(bound_room(&other,"123","@me:test").is_none());
        }
    }
}

pub fn room_terminal_button(show: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
    switch_button("room-terminal", "Terminal", false)
        .h(px(26.)).mr(px(6.))
        .tooltip("Open a private terminal in this Space (Ctrl+Shift+Space)")
        .on_click(move |_, window, cx| show(window, cx))
        .into_any_element()
}

pub fn terminal_bar(
    picker: Option<&AnyView>,
    label: String,
    active: PaneView,
    script: Option<bool>,
    details: Option<ChatDetails>,
    switch: impl Fn(AgentAction, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let inset = picker.and_then(|view| view.clone().downcast::<SessionPicker>().ok())
        .map_or(px(0.), |p| p.read(cx).caption_inset);
    details::agent_bar(inset, label, active, true, true, script, details, switch, cx)
}

pub struct ConversationSidebar {
    panel: Panel,
    picker: Entity<SessionPicker>,
    reveal: RevealChatTab,
    active: Option<String>,
    extra: Vec<(String, String, String)>,
    activity: HashMap<String, AgentActivity>,
    aliases: HashMap<String, String>,
    spaces: std::rc::Rc<Vec<ChatSpace>>,
    room_changes: Option<Subscription>,
    native_watch: Option<(EntityId, Subscription)>,
    scroll: ScrollHandle,
    revealed: Option<(String, usize)>,
}

impl ConversationSidebar {
    pub fn new(
        picker: &AnyView,
        window: &mut Window,
        reveal: RevealChatTab,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let picker = picker.clone().downcast::<SessionPicker>().ok()?;
        picker.update(cx, |p,_| p.reveal = Some(reveal.clone()));
        Some(cx.new(|cx| {
            let helper = picker.read(cx).helper.clone();
            let weak = cx.weak_entity();
            picker.update(cx, |p, _| p.sidebar = Some(weak));
            let panel = Panel::new(&helper, window, cx);
            cx.observe(&picker, |_, _, cx| cx.notify()).detach();
            if let Ok(deferred) = picker
                .read(cx)
                .rooms
                .clone()
                .downcast::<crate::DeferredRooms>()
            {
                cx.observe(&deferred, |_, _, cx| cx.notify()).detach();
            }
            Self {
                panel,
                picker,
                reveal,
                active: None,
                extra: Vec::new(),
                activity: HashMap::new(),
                aliases: HashMap::new(),
                spaces: Default::default(),
                room_changes: None,
                native_watch: None,
                scroll: ScrollHandle::new(),
                revealed: None,
            }
        }))
    }
    pub fn sync_spaces(
        &mut self,
        active: Option<String>,
        extra: Vec<(String, String, String)>,
        activity: HashMap<String, AgentActivity>,
        aliases: HashMap<String, String>,
        spaces: Vec<ChatSpace>,
        machines: Vec<String>,
        // An adjacent shell can have focus while a different pane displays Chat.
        visible_chat: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        let layout_changed = *self.spaces != spaces;
        if self.active != active
            || self.extra != extra || layout_changed || self.activity != activity
            || self.aliases != aliases
        {
            self.active = active;
            self.extra = extra;
            self.activity = activity;
            self.aliases = aliases;
            self.spaces = std::rc::Rc::new(spaces);
            cx.notify();
        }
        let ids = &self.spaces;
        self.picker.update(cx, |p, cx| {
            if layout_changed && p.details.is_some() { cx.notify(); }
            p.drafts
                .retain(|key, _| ids.iter().any(|s| s.keys.contains(key)));
            if p.machines != machines {
                for draft in p.drafts.values() {
                    draft.update(cx, |d, cx| d.update_hosts(&machines, cx));
                }
                p.machines = machines;
                cx.notify();
            }
        });
        // Returning from a terminal's Matrix view must reselect the original
        // tab even when its previous key still matches the last bound tab.
        if visible_chat.is_none() {
            self.picker.update(cx, |p, _| {
                if p.bound.take().is_some() { p.cancel_open(); }
            });
        }
        if let Some(chat) = visible_chat {
            let reveal = self.reveal.clone();
            self.picker.update(cx, |p, cx| {
                p.reveal = Some(reveal);
                if p.bound != chat {
                    p.cancel_open();
                    p.bound = chat;
                    p.pending = p.bound.is_some();
                    cx.notify();
                }
            });
        }
    }

    pub fn launch_failed(&self, id: &str, why: String, cx: &mut App) {
        if let Some(draft) = self.picker.read(cx).drafts.get(id).cloned() {
            draft.update(cx, |d, cx| d.launch_failed(why, cx));
        }
    }
    pub fn numbered(&self, number: usize, cx: &App) -> Option<SpaceTarget> {
        let index = number.checked_sub(1)?;
        self.panel.rows(self, cx).get(index).map(Conversation::target)
    }

    pub fn find(&self, cx: &mut App) {
        self.picker.update(cx, |p, cx| p.discover(cx));
    }

    pub fn terminal_error(&self, why: String, cx: &mut App) {
        self.picker.update(cx, |p, cx| {
            p.error = Some(why);
            cx.notify();
        });
    }

    pub fn agent_details(&self, close: bool, cx: &mut App) -> bool {
        self.picker.update(cx, |p, cx| {
            if p.bound.is_none() || p.pending || p.opening { return false; }
            if close {
                if p.details.take().is_none() { return false; }
            } else {
                let Some(session) = p.selected_session(cx) else { return false; };
                let key = session.chat_key();
                if p.selected_key(cx).as_ref() != Some(&key) { return false; }
                p.details = (p.details.as_ref() != Some(&key)).then_some(key);
            }
            cx.notify();
            true
        })
    }

    pub fn active_session(&self, cx: &App) -> Option<NativeSession> {
        self.picker.read(cx).selected_session(cx)
    }

    pub fn showing_session(&self, key: &str, cx: &App) -> bool {
        self.picker
            .read(cx)
            .selected_session(cx)
            .is_some_and(|s| s.chat_key() == key)
    }

    pub fn host_chat(&self, key: &str, window: &mut Window, cx: &mut App) -> Option<SpaceTarget> {
        self.picker.update(cx, |p, cx| {
            let row = p.conversations(cx).into_iter().find(|r| r.key() == key)?;
            p.cancel_open();
            p.open_native(row.session.clone()?, window, cx);
            Some(row.target())
        })
    }

    pub fn find_for_terminal(&self, machine: Option<String>, w: &mut Window, cx: &mut App) {
        self.picker.update(cx, |p, cx| {
            p.discover(cx);
            p.from_terminal = true;
            p.source = None;
            p.error = None;
            p.host_input.update(cx, |input, cx| {
                input.set_value(machine.unwrap_or_default(), w, cx)
            });
        });
    }
}

impl Render for ConversationSidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let matrix = crate::matrix_entity(&self.picker.read(cx).rooms, cx);
        if self.room_changes.is_none()
            && let Some(m) = &matrix
        {
            m.update(cx, |app, cx| {
                if let Some(host) = &mut app.host
                    && !host.workspace_sidebar
                {
                    host.workspace_sidebar = true;
                    app.sidebar_open = false;
                    cx.notify();
                }
            });
            self.room_changes = Some(cx.observe(m, |_, _, cx| cx.notify()));
        }
        self.picker.update(cx, |p, cx| p.refresh_links(cx));
        let active_native = matrix
            .as_ref()
            .and_then(|m| {
                m.read(cx)
                    .host
                    .as_ref()?
                    .selected_workspace
                    .as_ref()
                    .map(|p| p.1.clone())
            })
            .or_else(|| self.picker.read(cx).current.clone())
            .and_then(|v| v.downcast::<crate::app::MatrixApp>().ok())
            .filter(|v| v.read(cx).native.is_some());
        if active_native.as_ref().map(|v| v.entity_id()) != self.native_watch.as_ref().map(|p| p.0)
        {
            self.native_watch = active_native.map(|v| {
                (
                    v.entity_id(),
                    cx.observe(&v, |sidebar, v, cx| {
                        let app = v.read(cx);
                        let Some(n) = &app.native else { return };
                        let Some(m) = app
                            .snapshot
                            .messages
                            .iter()
                            .rev()
                            .find(|m| !m.body.trim().is_empty())
                        else {
                            return;
                        };
                        let item = (
                            m.body
                                .split_whitespace()
                                .take(30)
                                .collect::<Vec<_>>()
                                .join(" ")
                                .chars()
                                .take(160)
                                .collect(),
                            m.timestamp_ms,
                        );
                        let key = (n.session.machine.clone(), n.session.id.clone());
                        sidebar.picker.update(cx, |p, cx| {
                            if p.previews.get(&key) != Some(&item) {
                                p.previews.insert(key, item);
                                cx.notify();
                            }
                        });
                    }),
                )
            });
        }
        let picker = self.picker.read(cx);
        let rows = self.panel.rows(self, cx);
        let selecting = self.panel.sync_selection(&rows);
        let now = jiff::Timestamp::now().as_millisecond();
        let mut counts = [0usize; 3];
        for row in &rows {
            counts[usize::from(row.section())] += 1;
        }
        let selected = picker.selected_key(cx);
        let active_key = if picker.reveal.is_some() {
            self.active.as_deref()
        } else {
            selected.as_deref()
        };
        let selected_index = panel::selected_row(&rows, &self.spaces, active_key);
        let hosted = picker.reveal.is_some();
        let previews = picker.previews.clone();
        let mut list = v_flex()
            .id("workspace-conversations")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_2()
            .pb_1();
        let mut last_section = None;
        let mut headings = 0;
        let mut reveal = None;
        let locations = std::rc::Rc::new(
            matrix
                .as_ref()
                .map(|app| {
                    app.read(cx)
                        .snapshot
                        .spaces
                        .iter()
                        .filter(|s| s.can_add_rooms)
                        .map(|s| (s.name.clone(), s.id.clone(), s.child_ids.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        );
        for (i, row) in rows.into_iter().enumerate() {
            let section = row.section();
            if last_section != Some(section) {
                headings += 1;
                let rest = self.panel.list_label(cx);
                let title = ["Pinned", "Active", rest][usize::from(section)];
                let color = if section == 1 { cx.theme().primary } else { cx.theme().muted_foreground };
                list = list.child(
                    div()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .text_sm()
                        .text_color(crate::theme::control_ink(cx.theme().sidebar, color))
                        .child(format!("{title}  {}", counts[usize::from(section)])),
                );
                last_section = Some(section);
            }
            let active = selected_index == Some(i);
            let group = panel::space::owner(&row, &self.spaces);
            let label = row.title.clone();
            let mut detail = row
                .session
                .as_ref()
                .and_then(|s| previews.get(&(s.machine.clone(), s.id.clone())))
                .map(|p| p.0.clone())
                .unwrap_or_default();
            let mut unread = u64::from(row.facts.unread);
            let mut avatar = None;
            if let Some(app) = &matrix
                && let Some(room) = &row.room
            {
                let room = room.clone();
                let display = app.update(cx, |app, cx| {
                    let r = app.snapshot.rooms.iter().find(|r| r.id == room)?;
                    Some((
                        r.avatar.as_ref().map(|url| app.avatar_image(Some(url), &r.id, &r.name, 38., 19., cx)),
                        app.snapshot
                            .activity_previews
                            .get(&r.id)
                            .map(|p| crate::ui::workspace_preview(p, r.direct)),
                        r.unread,
                    ))
                });
                if let Some((image, line, count)) = display {
                    avatar = image;
                    if let Some(line) = line {
                        detail = line;
                    }
                    unread = count.max(unread);
                }
            }
            if let Some(space) = group.filter(|s| s.name != label) {
                detail = if detail.is_empty() {
                    space.name.clone()
                } else {
                    format!("{} · {detail}", space.name)
                };
            }
            let avatar = self.panel.generated(&row).or(avatar).map(IntoElement::into_any_element);
            let tile = row.tile(label, detail, avatar, unread, now, cx);
            let checkbox = self.selection_box(&row, cx);
            let key = row.key();
            if active {
                let at = (key.clone(), i + headings);
                if self.revealed.as_ref() != Some(&at) {
                    self.scroll.scroll_to_item(at.1);
                }
                reveal = Some(at);
            }
            let menu_row = row.clone();
            let reveal_space = self.reveal.clone();
            let spaces = self.spaces.clone();
            let item = div()
                .id(SharedString::from(key))
                .flex_none()
                .cursor_pointer()
                .px_2()
                .py_2()
                .rounded_md()
                .min_w_0()
                .truncate()
                .text_base()
                .text_color(cx.theme().foreground)
                .when(active && !selecting, |d| d.bg(cx.theme().secondary))
                .hover(|d| d.bg(cx.theme().secondary))
                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                    if this.select_click(&row, event.modifiers(), cx) { return; }
                    this.clear_local_unread(&row, cx);
                    (this.reveal)(row.target(), w, cx);
                    if !hosted {
                        this.picker.update(cx, |p, cx| p.choose(&row, w, cx));
                    }
                }))
                .child(if let Some(check) = checkbox {
                    h_flex().items_center().gap_2().child(check)
                        .child(div().min_w_0().flex_1().child(tile))
                } else { tile });
            let terminal = menu_row.space.as_deref().is_some_and(|k|k.starts_with("terminal/"));
            if !hosted || selecting {
                list = list.child(item);
                continue;
            }
            let sidebar = cx.weak_entity();
            let locations = locations.clone();
            let generated = self.panel.has_art(&menu_row);
            let edit = self.inline_editor(&menu_row, cx);
            list = list.child(item.context_menu(move |mut menu, w, cx| {
                let source = panel::space::owner(&menu_row, &spaces);
                if let Some(space) = source {
                    menu = panel::space::actions(menu, sidebar.clone(), space);
                }
                menu = menu.item(panel::selection::menu_item(sidebar.clone(), &menu_row));
                let available_spaces = locations
                    .iter()
                    .filter(|(_, _, children)| {
                        menu_row
                            .room
                            .as_ref()
                            .is_some_and(|id| !children.contains(id))
                    })
                    .map(|(title, id, _)| (title.clone(), id.clone()))
                    .collect();
                if menu_row.space.is_some() && menu_row.room.is_none() {
                    menu = menu.item(panel::visibility(&sidebar, &menu_row));
                    if !terminal { return menu; }
                } else {
                    menu = panel::context(menu, w, cx, &sidebar, &menu_row, generated, available_spaces);
                }
                let machine = source.and_then(|s| s.machine.as_ref());
                let available = spaces
                    .iter()
                    .filter(|s| s.machine.as_ref() == machine)
                    .filter(|s| !s.keys.iter().any(|k| k.starts_with("draft/")))
                    .filter(|s| !s.keys.iter().any(|k| menu_row.matches(k)))
                    .collect::<Vec<_>>();
                if let Some(space) = available.iter().find(|s| s.active) {
                    let open = reveal_space.clone();
                    let target = menu_row.placed(ChatPlacement::In(space.id.clone()));
                    menu = menu.item(PopupMenuItem::new("Move to current Space").on_click(
                        move |_, w, cx| {
                            open(target.clone(), w, cx);
                        },
                    ));
                }
                let others: Vec<_> = available
                    .into_iter()
                    .filter(|s| !s.active)
                    .map(|s| {
                        (
                            s.name.clone(),
                            menu_row.placed(ChatPlacement::In(s.id.clone())),
                        )
                    })
                    .collect();
                if !others.is_empty() {
                    let open = reveal_space.clone();
                    menu = menu.submenu("Move to Space", w, cx, move |mut list, _, _| {
                        for (name, target) in &others {
                            let open = open.clone();
                            let target = target.clone();
                            list = list.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, w, cx| {
                                    open(target.clone(), w, cx);
                                },
                            ));
                        }
                        list
                    });
                }
                if spaces
                    .iter()
                    .any(|s| s.keys.len() > 1 && s.keys.iter().any(|k| menu_row.matches(k)))
                {
                    let open = reveal_space.clone();
                    let target = menu_row.placed(ChatPlacement::Separate);
                    menu = menu.item(PopupMenuItem::new("Move to new Space").on_click(
                        move |_, w, cx| {
                            open(target.clone(), w, cx);
                        },
                    ));
                }
                menu
            }));
            if let Some(edit) = edit {
                list = list.child(edit);
            }
        }
        self.revealed = reveal;
        v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().foreground)
            .child(self.header(cx))
            .child(list)
            .child(self.footer(cx))
            .into_any_element()
    }
}

pub fn session_picker(
    helper: PathBuf,
    rooms: AnyView,
    matrix_signed_in: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find an agent chat"));
        let changes = cx.observe(&search, |_, _, cx| cx.notify());
        let rooms_changes =
            crate::matrix_entity(&rooms, cx).map(|e| cx.observe(&e, |_, _, cx| cx.notify()));
        let opened = saved_chats::path()
            .map(|p| saved_chats::read(&p))
            .transpose();
        let error = opened
            .as_ref()
            .err()
            .map(|e| format!("Couldn’t read saved conversations: {e}"));
        SessionPicker {
            caption_inset: px(0.),
            helper,
            rows: Vec::new(),
            search,
            host_input: cx.new(|cx| InputState::new(window, cx).placeholder("This computer")),
            rooms: rooms.clone(),
            matrix_signed_in,
            source: None,
            machine: None,
            generation: 0,
            workspace_name: None,
            _search_changes: changes,
            page: None,
            more: false,
            loading: false,
            error,
            opened: opened.ok().flatten().unwrap_or_default(),
            opening: false,
            checked: HashMap::new(),
            previews: HashMap::new(),
            refreshing: false,
            finding: false,
            from_terminal: false,
            details: None,
            sidebar: None,
            reveal: None,
            bound: None,
            pending: false,
            drafts: HashMap::new(),
            image_draft: None,
            machines: Vec::new(),
            _rooms_changes: rooms_changes,
            chats: Default::default(),
            installed: false,
            current: matrix_signed_in.then(|| rooms.clone()),
        }
    })
    .into()
}

fn cached_view(
    views: &std::cell::RefCell<HashMap<String, AnyView>>,
    session: &NativeSession,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let key = format!("{:?}/{}", session.machine, session.id);
    views
        .borrow_mut()
        .entry(key)
        .or_insert_with(|| native_view(session.clone(), None, window, cx))
        .clone()
}

impl SessionPicker {
    fn selected_key(&self, cx: &App) -> Option<String> {
        let view = self.current.as_ref()?;
        if view.entity_id() != self.rooms.entity_id() {
            let s = self.selected_session(cx)?;
            return Some(format!(
                "native/{}/{}",
                s.machine.as_deref().unwrap_or(""),
                s.id
            ));
        }
        let entity = crate::matrix_entity(&self.rooms, cx)?;
        let app = entity.read(cx);
        if let Some((id, _)) = app
            .host
            .as_ref()
            .and_then(|h| h.selected_workspace.as_ref())
        {
            return Some(id.clone());
        }
        Some(format!(
            "matrix/{}/{}",
            app.snapshot.user_id,
            app.navigation.selected_room.as_ref()?
        ))
    }

    fn cancel_open(&mut self) {
        self.details = None;
        self.generation += 1;
        self.opening = false;
        self.loading = false;
        self.pending = false;
    }

    // A tab restored by the shell can precede the account's first room snapshot.
    // Hold off displaying a different room's composer until the target is known.
    fn follow_space(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(reveal) = self.reveal.clone() else {
            return true;
        };
        let selected = self.selected_key(cx);
        if self.pending {
            let Some(key) = self.bound.as_deref() else {
                return false;
            };
            let Some(row) = self.conversations(cx).into_iter().find(|r| r.matches(key)) else {
                return false;
            };
            self.pending = false;
            if selected.as_deref() != Some(key) {
                self.current = None;
                self.choose(&row, window, cx);
            }
            return !self.opening;
        }
        if self.opening && self.bound.is_some() {
            return false;
        }
        // Following a link, restoring a room or opening a discovery result goes
        // through the same Space lookup as clicking a row.
        if let Some(key) = selected
            && self.bound.as_ref() != Some(&key)
            && let Some(row) = self.conversations(cx).into_iter().find(|r| r.matches(&key))
            && !self.bound.as_deref().is_some_and(|old| row.matches(old))
        {
            let target = if self.from_terminal && self.finding && row.session.is_some() {
                row.placed(ChatPlacement::Picked)
            } else {
                row.target()
            };
            self.finding = false;
            let before = self.bound.clone();
            let weak = cx.weak_entity();
            window.defer(cx, move |w, cx| {
                if let Some(picker) = weak.upgrade()
                    && picker.read(cx).bound == before
                    && picker.read(cx).selected_key(cx).as_ref() == Some(&key)
                {
                    reveal(target, w, cx);
                }
            });
        }
        true
    }

    fn selected_session(&self, cx: &App) -> Option<NativeSession> {
        let view = self.current.as_ref()?;
        if view.entity_id() != self.rooms.entity_id() {
            return view
                .clone()
                .downcast::<crate::app::MatrixApp>()
                .ok()?
                .read(cx)
                .native
                .as_ref()
                .map(|n| n.session.clone());
        }
        let app = crate::matrix_entity(&self.rooms, cx)?;
        let app = app.read(cx);
        let room = app.navigation.selected_room.as_ref();
        let local = app
            .host
            .as_ref()
            .and_then(|h| h.selected_workspace.as_ref())
            .map(|p| p.0.as_str());
        self.conversations(cx).into_iter().find_map(|r| {
            let s = r.session?;
            let key = format!("native/{}/{}", s.machine.as_deref().unwrap_or(""), s.id);
            (local.map_or(room.is_some() && r.room.as_ref() == room, |v| v == key)).then_some(s)
        })
    }
    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        self.cancel_open();
        self.current = Some(self.rooms.clone());
        self.finding = false;
        cx.notify();
    }
    fn discover(&mut self, cx: &mut Context<Self>) {
        self.cancel_open();
        self.from_terminal = false;
        self.current = None;
        self.finding = true;
        cx.notify();
    }
    fn refresh_links(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        let owner = crate::matrix_entity(&self.rooms, cx)
            .and_then(|app| {
                let app = app.read(cx);
                (app.snapshot.session_state == twayblade_core::auth::SessionState::Active)
                    .then(|| app.snapshot.user_id.clone())
            })
            .unwrap_or_default();
        let mut pending = Vec::new();
        for saved in &self.opened {
            if !saved.follow_mirror {
                continue;
            }
            let Some(s) = saved.session(&self.helper) else {
                continue;
            };
            let key = (owner.clone(), s.machine.clone(), s.id.clone());
            if self
                .checked
                .get(&key)
                .is_some_and(|at| at.elapsed().as_secs() < 120)
            {
                continue;
            }
            self.checked.insert(key, std::time::Instant::now());
            pending.push(s);
        }
        if pending.is_empty() {
            return;
        }
        self.refreshing = true;
        cx.spawn(async move |this, cx| {
            for session in pending {
                let who = owner.clone();
                let (s, binding, preview) = cx
                    .background_spawn(async move {
                        let binding = session.linked_room(&who)
                            .map(|room| SharedRoom { owner: who, room });
                        let preview = session.history().ok().and_then(|page| {
                            page["messages"].as_array()?.iter().rev().find_map(|m| {
                                if !matches!(m["role"].as_str(), Some("assistant" | "user")) {
                                    return None;
                                }
                                let line: String = m["text"]
                                    .as_str()?
                                    .split_whitespace()
                                    .take(30)
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(160)
                                    .collect();
                                (!line.is_empty()).then(|| {
                                    (line, (m["at"].as_f64().unwrap_or(0.) * 1000.) as i64)
                                })
                            })
                        });
                        let save_error = binding.as_ref().and_then(|shared| {
                            saved_chats::path()
                                .and_then(|path| saved_chats::link(&path, &session, shared).err())
                        });
                        (session, binding, (preview, save_error))
                    })
                    .await;
                if this
                    .update(cx, |p, cx| {
                        let (preview, save_error) = preview;
                        if let Some(e) = save_error {
                            p.error = Some(format!("Couldn’t save conversation link: {e}"));
                        }
                        if let Some(preview) = preview {
                            p.previews
                                .insert((s.machine.clone(), s.id.clone()), preview);
                        }
                        if let Some(link) = binding
                            && let Some(saved) = p
                                .opened
                                .iter_mut()
                                .find(|r| r.id == s.id && r.machine == s.machine)
                        {
                            saved.shared = Some(link);
                            p.install(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |p, cx| {
                p.refreshing = false;
                cx.notify();
            });
        })
        .detach();
    }
    fn conversations(&self, cx: &App) -> Vec<Conversation> {
        let (owner, rooms) = crate::room_inbox(&self.rooms, cx).unwrap_or_default();
        let mut paired = std::collections::HashSet::new();
        let mut rows = Vec::new();
        for saved in &self.opened {
            let Some(session) = saved.session(&self.helper) else {
                continue;
            };
            let room = saved
                .shared
                .as_ref()
                .filter(|r| r.owner == owner)
                .and_then(|r| rooms.iter().find(|m| m.encrypted && m.id == r.room));
            if let Some(r) = room {
                if !paired.insert(r.id.clone()) {
                    continue;
                }
            }
            rows.push(Conversation {
                space: None,
                activity: None,
                facts: Facts::default(),
                title: room.map_or_else(|| session.title.clone(), |r| r.name.clone()),
                time: room
                    .and_then(|r| r.latest_timestamp_ms)
                    .map_or(0, |n| n as i64)
                    .max(saved.last_message_ms.unwrap_or(0))
                    .max(
                        self.previews
                            .get(&(session.machine.clone(), session.id.clone()))
                            .map_or(0, |p| p.1),
                    ),
                pinned: room.is_some_and(|r| r.favourite),
                owner: owner.clone(),
                room: room.map(|r| r.id.clone()),
                session: Some(session),
            });
        }
        for room in rooms {
            if paired.insert(room.id.clone()) {
                rows.push(Conversation {
                    space: None,
                    activity: None,
                    facts: Facts::default(),
                    title: room.name,
                    time: room.latest_timestamp_ms.unwrap_or(0) as i64,
                    pinned: room.favourite,
                    owner: owner.clone(),
                    room: Some(room.id),
                    session: None,
                });
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse((r.pinned, r.time)));
        rows
    }

    fn choose(&mut self, row: &Conversation, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &row.session {
            self.open_native(session.clone(), w, cx);
        } else if let Some(id) = &row.room
            && crate::show_room(&self.rooms, &row.owner, id, false, w, cx)
        {
            self.current = Some(self.rooms.clone());
            cx.notify();
        }
    }
    fn install(&mut self, cx: &mut Context<Self>) {
        let rows = self
            .opened
            .iter()
            .filter_map(|saved| {
                let session = saved.session(&self.helper)?;
                let id = format!(
                    "native/{}/{}",
                    session.machine.as_deref().unwrap_or(""),
                    session.id
                );
                let views = self.chats.clone();
                let title = session.title.clone();
                let time = saved.last_message_ms.and_then(|n| n.try_into().ok());
                Some(crate::hosted::WorkspaceRow {
                    row: crate::backend::Room {
                        id,
                        name: title,
                        latest_timestamp_ms: time,
                        direct: true,
                        ..Default::default()
                    },
                    shared: saved
                        .shared
                        .as_ref()
                        .map(|r| (r.owner.clone(), r.room.clone())),
                    open: std::rc::Rc::new(move |w, cx| {
                        let view = cached_view(&views, &session, w, cx);
                        let focus = chat_focus(&view, cx);
                        (view, focus)
                    }),
                })
            })
            .collect();
        crate::install_workspace(&self.rooms, rows, cx);
        self.installed = true;
    }
    pub(crate) fn workspace_name(
        &mut self,
        name: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if name != self.workspace_name {
            self.workspace_name = name;
            cx.notify();
        }
    }
    pub(crate) fn focus(&self, cx: &App) -> Option<FocusHandle> {
        if let Some(draft) = self.bound.as_ref().and_then(|id| self.drafts.get(id)) {
            return Some(draft.read(cx).focus(cx));
        }
        if let Some(chat) = &self.current {
            return chat_focus(chat, cx);
        }
        Some(
            if self.source.is_some() {
                self.search.read(cx)
            } else {
                self.host_input.read(cx)
            }
            .focus_handle(cx),
        )
    }

    fn load(&mut self, page: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let helper = self.helper.clone();
        let Some(source) = self.source else {
            self.loading = false;
            return;
        };
        let machine = self.machine.clone();
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { read_catalog(&helper, machine.as_deref(), source, page) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(catalog) => {
                        if page == 0 {
                            this.rows.clear();
                        }
                        for row in catalog.sessions {
                            if row.kind == source
                                && row.session(&this.helper).is_some()
                                && !this.rows.iter().any(|old| old.id == row.id)
                            {
                                this.rows.push(row);
                            }
                        }
                        this.rows.sort_by_key(|r| std::cmp::Reverse(r.time()));
                        this.page = Some(page);
                        this.more = catalog.truncated;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, session: NativeSession, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening {
            return;
        }
        self.opening = true;
        self.error = None;
        cx.notify();
        let time = self
            .rows
            .iter()
            .find(|r| r.id == session.id && session.machine == self.machine)
            .map(Row::time)
            .filter(|n| *n > 0);
        // Opening a host session never waits for Matrix. The background
        // binding refresh only updates Chat Details.
        let old = self
            .opened
            .iter()
            .find(|r| r.id == session.id && r.machine == session.machine)
            .and_then(|r| r.shared.clone());
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let (session, saved) = cx
                .background_spawn(async move {
                    let saved = saved_chats::path()
                        .ok_or_else(|| std::io::Error::other("Missing local profile"))
                        .and_then(|path| {
                            saved_chats::put(&path, SavedChat::remember(&session, old, time))
                        });
                    (session, saved)
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if let Ok(rows) = &saved {
                    this.opened = rows.clone();
                    this.install(cx);
                }
                if this.generation != generation {
                    return;
                }
                this.opening = false;
                this.open_native(session, w, cx);
                if let Err(e) = saved {
                    this.error = Some(format!("Couldn’t save conversation: {e}"));
                }
            });
        })
        .detach();
    }

    fn open_native(&mut self, session: NativeSession, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let view = cached_view(&self.chats, &session, window, cx);
        if let Some(focus) = chat_focus(&view, cx) {
            focus.focus(window, cx);
        }
        self.current = Some(view);
        cx.notify();
    }
}

impl Render for SessionPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._rooms_changes.is_none()
            && let Some(e) = crate::matrix_entity(&self.rooms, cx)
        {
            self._rooms_changes = Some(cx.observe(&e, |_, _, cx| cx.notify()));
        }
        if !self.installed {
            self.install(cx);
        }
        let mut panel = v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        if let Some(id) = self.bound.clone().filter(|id| id.starts_with("draft/")) {
            self.pending = false;
            if !self.drafts.contains_key(&id) {
                let weak = cx.weak_entity();
                let draft = crate::draft::Draft::new(
                    id.clone(),
                    self.rooms.clone(),
                    self.helper.clone(),
                    self.machines.clone(),
                    std::rc::Rc::new(move |target, w, cx| {
                        if let Some(p) = weak.upgrade() {
                            if matches!(&target,SpaceTarget::Chat{key,..} if key.starts_with("native/"))
                                && let Some(path) = saved_chats::path()
                                && let Ok(rows) = saved_chats::read(&path)
                            {
                                p.update(cx, |p, cx| {
                                    p.opened = rows;
                                    p.install(cx);
                                    cx.notify();
                                });
                            }
                            let show = p.read(cx).reveal.clone();
                            if let Some(show) = show {
                                show(target, w, cx);
                            }
                        }
                    }),
                    window,
                    cx,
                );
                if self.image_draft.as_ref().is_some_and(|(key, _)| key == &id)
                    && let Some((_, bot)) = self.image_draft.take()
                {
                    draft.update(cx, |d, cx| d.prepare_avatar(&bot, window, cx));
                }
                self.drafts.insert(id.clone(), draft);
            }
            return panel.child(self.drafts[&id].clone());
        }
        if !self.follow_space(window, cx) {
            return panel
                .items_center()
                .justify_center()
                .child(if self.opening {
                    "Opening chat…"
                } else {
                    "Waiting for this conversation. Choose another Space or connect to Matrix."
                });
        }
        if let Some(chat) = self.current.clone() {
            let active = self.selected_session(cx);
            if let Some(session) = active {
                let key = session.chat_key();
                let on_host = self.selected_key(cx).as_ref() == Some(&key);
                let room = self
                    .conversations(cx)
                    .into_iter()
                    .find(|r| r.key() == key)
                    .and_then(|r| r.room.map(|id| (r.owner, id)));
                let host = session.machine.as_deref().unwrap_or("This computer");
                let label = if on_host {
                    let agent = match session.provider.as_str() {
                        "claude" => "Claude Code",
                        "codex" => "Codex",
                        "corteza" => "Corteza",
                        other => other,
                    };
                    format!("{agent} · {host}")
                } else {
                    "Matrix room".to_owned()
                };
                let details = (self.details.as_ref() == Some(&key)).then(|| ChatDetails {
                    space: self.sidebar.as_ref().and_then(|side| side.upgrade())
                        .and_then(|side| ConversationSidebar::space_line(&side, None, cx)),
                    machine: session.machine.clone(),
                    session: Some(session.native_id.clone()),
                    mirror: match &room {
                        Some((_, id)) => Mirror::Linked(id.clone()),
                        None if crate::matrix_account(&self.rooms, cx).is_none() => Mirror::SignedOut,
                        None => Mirror::Unavailable,
                    },
                });
                let route = cx.try_global::<TerminalRoute>().map(|r| r.0.clone());
                let mode = if on_host { PaneView::Chat } else { PaneView::Matrix };
                let weak = cx.weak_entity();
                panel = panel.child(details::agent_bar(
                    self.caption_inset, label, mode, route.is_some(),
                    matches!(session.provider.as_str(), "codex" | "claude"),
                    None, details, move |action, w, cx| {
                        let _ = weak.update(cx, |p, cx| {
                            if matches!(action, AgentAction::Share) {
                                p.share_session(session.clone(), cx);
                                if let Some((owner, id)) = &room
                                    && crate::open_linked_room(&p.rooms, owner, id, w, cx)
                                {
                                    p.current = Some(p.rooms.clone());
                                }
                                return;
                            }
                            let AgentAction::Show(view) = action else {
                                p.details = (p.details.as_ref() != Some(&key)).then(|| key.clone());
                                cx.notify();
                                return;
                            };
                            p.details = None;
                            p.error = None;
                            match view {
                                PaneView::Chat => p.open_native(session.clone(), w, cx),
                                PaneView::Terminal => {
                                    if let Some(route) = route.clone() {
                                        let session = session.clone();
                                        cx.defer(move |cx| route(session, cx));
                                    }
                                }
                                PaneView::Matrix => {
                                    if let Some((owner, id)) = &room
                                        && crate::open_linked_room(&p.rooms, owner, id, w, cx)
                                    {
                                        p.current = Some(p.rooms.clone());
                                    } else {
                                        p.error = Some("This Matrix room is unavailable.".into());
                                    }
                                }
                            }
                            cx.notify();
                        });
                    }, cx,
                ));
            }
            return panel
                .when_some(self.error.clone(), |p, e| p.child(e))
                .child(div().flex_1().min_h_0().child(chat));
        }
        if !self.finding {
            return panel
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    Button::new("discover-home")
                        .label("Find conversations")
                        .on_click(cx.listener(|p, _, _, cx| p.discover(cx))),
                )
                .child(
                    Button::new("connect-home")
                        .ghost()
                        .label("Connect to Matrix")
                        .on_click(cx.listener(|p, _, _, cx| p.connect(cx))),
                );
        }
        if self.source.is_none() {
            let mut choices = v_flex()
                .w_full()
                .max_w(px(500.))
                .gap_3()
                .p_4()
                .child(div().text_xl().child(if self.from_terminal {
                    "Choose the conversation open in this terminal"
                } else {
                    "Where do you want to start?"
                }))
                .when(!self.from_terminal, |v| {
                    v.child(
                        Button::new("start-matrix")
                            .label(if self.matrix_signed_in {
                                "Open Matrix rooms"
                            } else {
                                "Sign in to Matrix"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.current = Some(this.rooms.clone());
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Human conversations and Cerebelo agents"),
                    )
                    .child(div().mt_3().child("Discover agent chats"))
                })
                .when(self.from_terminal, |v| {
                    v.child(div().text_sm().child(
                        "Select the agent, then its conversation. This only links the two views.",
                    ))
                })
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Machine · leave blank for this computer, or enter an SSH alias"),
                )
                .child(Input::new(&self.host_input));
            for (source, label) in [
                ("codex", "Codex"),
                ("claude", "Claude Code"),
                ("corteza", "Corteza"),
            ] {
                choices = choices.child(Button::new(source).label(label).on_click(cx.listener(
                    move |this, _, w, cx| {
                        let host = this.host_input.read(cx).value().trim().to_owned();
                        if !host.is_empty() && !valid_alias(&host) {
                            this.error = Some("Enter an SSH host name or configured alias.".into());
                            cx.notify();
                            return;
                        }
                        this.machine = (!host.is_empty()).then_some(host);
                        this.source = Some(source);
                        this.search
                            .update(cx, |input, cx| input.set_value("", w, cx));
                        this.load(0, w, cx);
                    },
                )));
            }
            if self.opening {
                choices = choices.child("Opening conversation…");
            }
            if let Some(e) = &self.error {
                choices = choices.child(e.clone());
            }
            return panel.child(
                v_flex()
                    .size_full()
                    .id("start-choices")
                    .overflow_y_scroll()
                    .items_center()
                    .child(choices),
            );
        }
        panel = panel.child(
            h_flex()
                .gap_2()
                .p_2()
                .child(
                    Button::new("start-over")
                        .ghost()
                        .label("‹  Find conversations")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.generation += 1;
                            this.loading = false;
                            this.rows.clear();
                            this.page = None;
                            this.more = false;
                            this.error = None;
                            this.source = None;
                            cx.notify();
                        })),
                )
                .child(div().flex_1().child(Input::new(&self.search)))
                .child(
                    Button::new("refresh-sessions")
                        .ghost()
                        .label("Refresh")
                        .disabled(self.loading)
                        .on_click(cx.listener(|this, _, w, cx| this.load(0, w, cx))),
                ),
        );
        let place = self.machine.as_deref().unwrap_or("This computer");
        let source = match self.source {
            Some("claude") => "Claude Code",
            Some("codex") => "Codex",
            _ => "Corteza",
        };
        panel = panel.child(div().px_2().text_sm().child(format!("{source} · {place}")));
        let query = self.search.read(cx).value().to_lowercase();
        let mut list = v_flex()
            .id("session-results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        let mut count = 0;
        if self.opening {
            list = list.child("Opening conversation…");
        }
        for row in &self.rows {
            let local_name = self
                .workspace_name
                .as_ref()
                .filter(|(id, _)| self.machine.is_none() && *id == row.id)
                .map(|(_, name)| name.as_str());
            if !format!("{} {} {}", local_name.unwrap_or(""), row.title(), row.kind)
                .to_lowercase()
                .contains(query.trim())
            {
                continue;
            }
            let Some(mut session) = row.session(&self.helper) else {
                continue;
            };
            session.machine = self.machine.clone();
            if let Some(name) = local_name {
                session.title = name.into();
            }
            let at = crate::model::local_time(row.time())
                .filter(|_| row.time() > 0)
                .map(|date| date.strftime("%b %-d, %H:%M").to_string())
                .unwrap_or_default();
            list = list.child(
                h_flex()
                    .id(SharedString::from(session.id.clone()))
                    .cursor_pointer()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .hover(|s| s.bg(cx.theme().secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(session.title.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{}  {at}", session.provider)),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.open(session.clone(), w, cx))),
            );
            count += 1;
        }
        if let Some(error) = &self.error {
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(error.clone())
                    .child(crate::ui::copy_button(
                        "copy-session-error",
                        "Copy error",
                        error.clone().into(),
                    )),
            );
        } else if self.loading {
            list = list.child("Loading sessions…");
        } else if count == 0 {
            list = list.child(if query.trim().is_empty() {
                "No chats found on the selected machine."
            } else {
                "No matching chats."
            });
        }
        if self.more {
            list = list.child(
                Button::new("more-sessions")
                    .ghost()
                    .label("Show more sessions")
                    .disabled(self.loading)
                    .on_click(
                        cx.listener(|this, _, w, cx| this.load(this.page.unwrap_or(0) + 1, w, cx)),
                    ),
            );
        }
        panel.child(list)
    }
}
