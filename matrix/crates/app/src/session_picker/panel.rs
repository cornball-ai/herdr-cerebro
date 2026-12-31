//! Shared navigation for host conversations and Matrix rooms.
mod preferences;
pub(super) mod selection;
pub(super) mod space;
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputEvent;
use serde::Serialize;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

#[derive(Default, Clone, Copy, PartialEq)]
enum Filter {
    #[default]
    All,
    Unread,
    Groups,
    Bots,
    Hidden,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Local {
    #[serde(skip_serializing_if = "is_false")]
    by_space: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    inactive_days: Option<u16>,
    hidden: bool,
    muted: bool,
    unread: bool,
    pinned: bool,
    low: bool,
    tags: Vec<String>,
    art: Option<u32>,
}

#[derive(Clone, Default)]
pub(super) struct Facts {
    pub bot: bool,
    pub group: bool,
    pub muted: bool,
    pub unread: bool,
    pub low: bool,
    pub hidden: bool,
    // A live pane can move. A different session can later use the same pane.
    pub visibility_id: Option<String>,
}

impl Conversation {
    fn visibility_key(&self) -> String {
        self.facts.visibility_id.clone().or_else(|| self.room_key()).unwrap_or_else(|| self.key())
    }
}

fn matches_room(room: &crate::backend::Room, query: &str) -> bool {
    [Some(room.id.as_str()), room.partner.as_deref(), room.list_peer.as_deref(),
        room.peer_name.as_deref()].into_iter().flatten()
        .any(|s| s.to_lowercase().contains(query))
}

// Only offer the shortcut for exactly two explicit DMs with one Matrix ID.
// Room titles and avatar/display hints never establish a match.
fn other_dm<'a>(
    current: &str, rooms: &'a [crate::backend::Room],
) -> Option<&'a crate::backend::Room> {
    let dm = |r: &crate::backend::Room| r.direct && !r.is_space && !r.public;
    let selected = rooms.iter().find(|r| r.id == current && dm(r))?;
    let peer = selected.partner.as_deref()?.strip_prefix('@')?;
    if !peer.contains(':') { return None; }
    let mut others = rooms.iter()
        .filter(|r| r.id != current && dm(r) && r.partner == selected.partner);
    let one = others.next()?;
    others.next().is_none().then_some(one)
}

impl Facts {
    fn visible(&self, filter: Filter) -> bool {
        if filter == Filter::Hidden {
            return self.hidden;
        }
        !self.hidden
            && match filter {
                Filter::All => true,
                Filter::Unread => self.unread,
                Filter::Groups => self.group,
                Filter::Bots => self.bot,
                Filter::Hidden => false,
            }
    }
}

pub(super) struct Panel {
    search: Entity<InputState>,
    tag: Entity<InputState>,
    filters: bool,
    filter: Filter,
    machine: preferences::Machine,
    include_older: bool,
    local: HashMap<String, Local>,
    bots: Vec<String>,
    pending: Option<(Conversation, Action)>,
    rename: Option<space::Rename>,
    selection: Option<selection::Selection>,
    notice: Option<String>,
}

// The model owns focus. A live room link can change the label and chat key
// of the focused pane, but never which Space or pane the user selected.
pub(super) fn selected_row(
    rows: &[Conversation], spaces: &[ChatSpace], key: Option<&str>,
) -> Option<usize> {
    if let Some(space) = spaces.iter().find(|s| s.active)
        && let Some(index) = rows.iter().position(|r| r.space.as_ref() == Some(&space.id))
    {
        return Some(index);
    }
    let key = key?;
    rows.iter().position(|r| r.matches(key))
}

// Focus follows the chat key, including when a room is linked mid-turn.
// Reordering the sidebar must never focus another tab or freeze a stale rank.
fn order_rows(rows: &mut [Conversation]) {
    rows.sort_by_key(Conversation::order);
}

// Collapse only multi-conversation Spaces. Unassigned Matrix rooms and DMs
// keep their own identities and continue to receive their own unread counts.
fn group_by_space(rows: &mut Vec<Conversation>, spaces: &[ChatSpace]) {
    // A lone conversation keeps its actions and target under the Space name.
    for row in rows.iter_mut() {
        if let Some(space) = space::owner(row, spaces).filter(|s| s.keys.len() == 1) {
            row.title = space.name.clone();
        }
    }
    for space in spaces.iter().filter(|s| s.keys.len() > 1) {
        let belongs = |r: &Conversation| space.keys.iter().any(|k| r.matches(k));
        let mut members = rows.iter().filter(|r| belongs(r));
        let Some(first) = members.next() else { continue };
        let mut group = Conversation {
            space: Some(space.id.clone()), title: space.name.clone(),
            pinned: first.pinned, time: first.time, facts: first.facts.clone(),
            activity: first.activity.clone(), owner: String::new(), room: None, session: None,
        };
        // Compare members' own timestamps. A newer idle tab may set the Space
        // time, but it must not replace the working tab's status.
        let activity_rank = |r: &Conversation| match r.activity.as_ref().map(|a| a.status) {
            Some("working") => (2, r.time),
            Some("typing") => (1, r.time),
            _ => (0, r.time),
        };
        let mut best = activity_rank(first);
        for row in members {
            group.pinned |= row.pinned;
            group.facts.unread |= row.facts.unread;
            group.facts.bot |= row.facts.bot;
            let rank = activity_rank(row);
            if rank > best {
                best = rank;
                group.activity = row.activity.clone();
            }
            group.time = group.time.max(row.time);
        }
        rows.retain(|r| !belongs(r));
        group.facts.visibility_id = Some(space_visibility(space));
        rows.push(group);
    }
}

fn space_visibility(space: &ChatSpace) -> String {
    format!("space/{}/{}", space.machine.as_deref().unwrap_or(""), space.id)
}

// An already-saved journal may also be present as a live terminal or a
// confirmed room. Only suppress its local shortcut while that exact row exists.
fn merge_shortcuts(rows: &mut Vec<Conversation>, aliases: &HashMap<String, String>) {
    if aliases.is_empty() { return; }
    // Keep the terminal as the click target. Only a host-confirmed whole-room
    // binding can lend it Matrix actions, unread counts and search metadata.
    let live: HashMap<_, _> = rows.iter().enumerate()
        .filter_map(|(index, row)| Some((row.space.clone()?, index)))
        .collect();
    let mut merged = std::collections::HashSet::new();
    for i in 0..rows.len() {
        if rows[i].space.is_some() { continue; }
        let Some(room) = rows[i].room_key() else { continue; };
        let Some(target) = aliases.get(&room).and_then(|key| live.get(key)).copied()
            else { continue; };
        rows[target].room = rows[i].room.clone();
        rows[target].owner = rows[i].owner.clone();
        rows[target].pinned = rows[i].pinned;
        rows[target].time = rows[target].time.max(rows[i].time);
        merged.insert(room);
    }
    let visible = rows.iter().flat_map(|r| [Some(r.key()), r.room_key()])
        .flatten().collect::<std::collections::HashSet<_>>();
    rows.retain(|row| {
        if row.space.is_none() && row.room_key().is_some_and(|id| merged.contains(&id)) {
            return false;
        }
        let identity = row.visibility_key();
        row.room.is_some() || !aliases.get(&identity)
            .is_some_and(|key| *key != row.key() && visible.contains(key))
    });
}

fn is_false(value: &bool) -> bool { !*value }

fn settings_path() -> std::io::Result<PathBuf> {
    saved_chats::path()
        .map(|p| p.with_file_name("chat-list.json"))
        .ok_or_else(|| std::io::Error::other("Missing local profile"))
}

fn persist(data: &HashMap<String, Local>) -> std::io::Result<()> {
    let path = settings_path()?;
    std::fs::create_dir_all(path.parent().expect("profile directory"))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut out = std::fs::OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let save = (|| {
        out.write_all(&serde_json::to_vec(data)?)?;
        out.sync_all()?;
        std::fs::rename(&tmp, &path)
    })();
    if save.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    save
}

impl Panel {
    pub fn new(helper: &Path, w: &mut Window, cx: &mut Context<ConversationSidebar>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search"));
        let tag = cx.new(|cx| InputState::new(w, cx).placeholder("Tag name"));
        cx.subscribe_in(&search, w, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                if this.panel.selection.is_some() { return; }
                if let Some(target) = this.numbered(1, cx) {
                    (this.reveal)(target, w, cx);
                } else if !this.panel.query(cx).starts_with('!') {
                    this.search_history(w, cx);
                }
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&tag, w, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.confirm(w, cx);
            }
        })
        .detach();
        let loaded = settings_path().and_then(|p| match std::fs::read(p) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(e),
        });
        Self {
            search,
            tag,
            filters: false,
            filter: Filter::All,
            machine: Default::default(),
            include_older: false,
            bots: crate::draft::bot_ids(helper),
            notice: loaded
                .as_ref()
                .err()
                .map(|e| format!("Couldn’t read chat settings. {e}")),
            local: loaded.unwrap_or_default(),
            pending: None,
            rename: None,
            selection: None,
        }
    }
    pub(super) fn grouped(&self) -> bool {
        self.local.get("sidebar").is_some_and(|prefs| prefs.by_space)
    }

    pub(super) fn list_label(&self, cx: &App) -> &'static str {
        match self.filter {
            Filter::Hidden => "Hidden chats",
            Filter::All if self.grouped() && self.query(cx).is_empty() => "Spaces",
            _ => "Conversations",
        }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    pub fn rows(&self, sidebar: &ConversationSidebar, cx: &App) -> Vec<Conversation> {
        let picker = sidebar.picker.read(cx);
        let query = self.query(cx);
        let raw = self.search.read(cx).value();
        let room_id = raw.trim().starts_with('!').then(|| raw.trim());
        let matrix = crate::matrix_entity(&picker.rooms, cx);
        let account = matrix.as_ref().map(|v| v.read(cx));
        let rooms: HashMap<_, _> = account
            .into_iter()
            .flat_map(|a| a.snapshot.rooms.iter())
            .map(|r| (r.id.as_str(), r))
            .collect();
        let mut rows = picker.conversations(cx);
        rows.extend(sidebar.extra.iter().map(|(space, title, identity)| Conversation {
            space: Some(space.clone()), activity: None,
            facts: Facts { visibility_id: Some(identity.clone()), ..Default::default() },
            title: title.clone(), time: 0, pinned: false, owner: String::new(),
            room: None, session: None,
        }));
        merge_shortcuts(&mut rows, &sidebar.aliases);
        let now = jiff::Timestamp::now().as_millisecond();
        rows.retain_mut(|r| {
            let key = r.key();
            r.activity = sidebar.activity.get(&key)
                .or_else(|| r.room_key().as_ref().and_then(|room| sidebar.activity.get(room)))
                .cloned();
            if let Some(a) = &r.activity {
                r.time = r.time.max(a.changed_ms);
            }
            let local = self.local.get(&key);
            let room = r.room.as_deref().and_then(|id| rooms.get(id).copied());
            let partner = room
                .and_then(|m| m.partner.as_deref().or(m.list_peer.as_deref()))
                .unwrap_or_default();
            let is_bot = r.session.is_some() || r.activity.is_some()
                || self.bots.iter().any(|s| s == partner)
                || matches!(
                    partner.split(':').next(),
                    Some("@codex" | "@claude" | "@corteza")
                );
            if let Some(m) = room
                && let Some(a) = account
                && !a.snapshot.offline && !a.snapshot.no_network
                && let Some(writers) = a.snapshot.sidebar_typing.get(&m.id)
                && !writers.is_empty()
                && !r.active_turn()
            {
                let working = writers.iter().all(|id| {
                    (is_bot && id == partner) || self.bots.contains(id)
                });
                let speaker = if m.direct || writers.len() != 1 {
                    String::new()
                } else {
                    writers[0].split(':').next().unwrap_or_default()
                        .trim_start_matches('@').to_owned()
                };
                r.activity = Some(AgentActivity {
                    program: speaker, status: if working { "working" } else { "typing" },
                    machine: None, changed_ms: 0,
                });
            }
            let mut facts = Facts {
                bot: is_bot,
                group: room.is_some_and(|m| !m.direct && !is_bot),
                hidden: self.local.get(&r.visibility_key()).is_some_and(|p| p.hidden),
                visibility_id: r.facts.visibility_id.clone(),
                ..Default::default()
            };
            if let Some(m) = room {
                facts.unread = m.unread > 0 || m.mentions > 0;
                facts.muted = m.muted;
                facts.low = m.archived;
            } else if let Some(p) = local {
                facts.unread = p.unread;
                facts.muted = p.muted;
                facts.low = p.low;
                r.pinned = p.pinned;
            }
            if room.is_none() {
                facts.unread |= r.activity.as_ref()
                    .is_some_and(|a| matches!(a.status, "done" | "blocked"));
            }
            r.facts = facts;
            if let Some(id) = room_id {
                return r.room.as_deref() == Some(id) && r.facts.hidden == (self.filter == Filter::Hidden);
            }
            if !r.facts.visible(self.filter)
                || !self.includes(r, &sidebar.spaces, !query.is_empty(), now)
            {
                return false;
            }
            if query.is_empty()
                || r.title.to_lowercase().contains(&query)
                || space::matches_space(r, &sidebar.spaces, &query)
                || room.is_some_and(|m| matches_room(m, &query))
                || local.is_some_and(|p| {
                    p.tags
                        .iter()
                        .any(|t| t.to_lowercase().contains(query.trim_start_matches('#')))
                })
            {
                return true;
            }
            if let Some(s) = &r.session
                && (s.provider.contains(&query)
                    || picker
                        .previews
                        .get(&(s.machine.clone(), s.id.clone()))
                        .is_some_and(|(text, _)| text.to_lowercase().contains(&query)))
            {
                return true;
            }
            room.and_then(|m| {
                account?.snapshot.activity_previews.get(&m.id).map(|p| {
                    crate::ui::workspace_preview(p, m.direct)
                        .to_lowercase()
                        .contains(&query)
                })
            })
            .unwrap_or(false)
        });
        // Search and filters always expose the matching chat, even inside a group.
        if self.grouped() && self.filter == Filter::All && query.is_empty() {
            group_by_space(&mut rows, &sidebar.spaces);
            rows.retain(|r| !self.local.get(&r.visibility_key()).is_some_and(|p| p.hidden));
        } else if self.filter == Filter::Hidden && room_id.is_none() {
            for s in sidebar.spaces.iter() {
                let id = space_visibility(s);
                if self.local.get(&id).is_some_and(|p| p.hidden)
                    && s.name.to_lowercase().contains(&query)
                {
                    rows.push(Conversation {
                        space: Some(s.id.clone()), title: s.name.clone(), time: 0,
                        activity: None, pinned: false, owner: String::new(), session: None,
                        room: None, facts: Facts { hidden: true, visibility_id: Some(id),
                            ..Default::default() },
                    });
                }
            }
        }
        order_rows(&mut rows);
        rows
    }
}

impl ConversationSidebar {
    pub fn cancel_search(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panel.selection.take().is_some() {
            cx.notify();
            return true;
        }
        if self.panel.rename.take().is_some() {
            cx.notify();
            return true;
        }
        if self.panel.pending.take().is_some() {
            cx.notify();
            return true;
        }
        if !self.panel.search.read(cx).focus_handle(cx).is_focused(w) {
            return false;
        }
        if !self.panel.query(cx).is_empty() {
            self.panel.search.update(cx, |i, cx| i.set_value("", w, cx));
        } else if let Some(focus) = self.picker.read(cx).focus(cx) {
            focus.focus(w, cx)
        }
        cx.notify();
        true
    }

    pub fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.panel.search.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    fn search_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let text = self.panel.search.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let rooms = self.picker.read(cx).rooms.clone();
        if let Some(app) = crate::matrix_entity(&rooms, cx) {
            let Some(row) = self
                .picker
                .read(cx)
                .conversations(cx)
                .into_iter()
                .find(|r| r.room.is_some() && self.active.as_ref().is_some_and(|s| r.matches(s)))
                .or_else(|| {
                    self.picker
                        .read(cx)
                        .conversations(cx)
                        .into_iter()
                        .find(|r| r.room.is_some())
                })
            else {
                return;
            };
            (self.reveal)(row.target(), w, cx);
            if let Some(id) = row.room
                && crate::show_room(&rooms, &row.owner, &id, false, w, cx)
            {
                self.picker.update(cx, |p, cx| p.connect(cx));
                app.update(cx, |a, cx| {
                    a.search
                        .update(cx, |input, cx| input.set_value(text, w, cx));
                    a.spotlight_open = false;
                    a.search_all_rooms = true;
                    a.run_message_search(w, cx);
                });
            }
        }
    }

    pub fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let rooms = self.picker.read(cx).rooms.clone();
        let profile = crate::matrix_entity(&rooms, cx)
            .and_then(|app| {
                app.update(cx, |a, cx| {
                    let id = a.snapshot.user_id.clone();
                    (!id.is_empty()).then(|| a.own_menu(id, cx))
                })
            })
            .unwrap_or_else(|| {
                let weak = cx.weak_entity();
                let settings = cx.try_global::<crate::ui::settings::SettingsRoute>().map(|r| r.0.clone());
                Button::new("profile")
                    .ghost()
                    .icon(IconName::User)
                    .accessibility_label("Profile and settings")
                    .tooltip("Profile and settings")
                    .dropdown_menu(move |mut menu, _, _| {
                        if let Some(route) = settings.clone() {
                            menu = menu.item(PopupMenuItem::new("Settings…")
                                .icon(IconName::Settings)
                                .on_click(move |_, _, cx| {
                                    let route = route.clone();
                                    cx.defer(move |cx| route("list".into(), cx));
                                }));
                        }
                        let side = weak.clone();
                        menu.item(PopupMenuItem::new("Connect Matrix").on_click(move |_, w, cx| {
                            let _ = side.update(cx, |this, cx| {
                                (this.reveal)(SpaceTarget::Find, w, cx);
                                this.picker.update(cx, |p, cx| p.connect(cx));
                            });
                        }))
                    })
                    .into_any_element()
            });
        let show = self.panel.filters;
        let toggle = if show {
            "Hide space filters"
        } else {
            "Show space filters"
        };
        let group = h_flex()
            .px_1()
            .py_2()
            .gap_1()
            .items_center()
            .child(profile)
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(&self.panel.search)
                        .aria_label("Search")
                        .text_size(rems(0.94))
                        .cleanable(true),
                ),
            )
            .child(
                Button::new("new-chat")
                    .ghost()
                    .icon(IconName::SquarePen)
                    .accessibility_label("New Chat")
                    .tooltip("New Chat  Ctrl+N")
                    .size(px(30.))
                    .on_click(cx.listener(|this, _, w, cx| (this.reveal)(SpaceTarget::New, w, cx))),
            )
            .child(
                Button::new("space-filters")
                    .ghost()
                    .size(px(28.))
                    .accessibility_label(toggle)
                    .tooltip(toggle)
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(3.))
                            .children([17., 12., 6.].map(|width| {
                                div()
                                    .w(px(width))
                                    .h(px(2.))
                                    .rounded_full()
                                    .bg(cx.theme().foreground)
                            })),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.panel.filters = !this.panel.filters;
                        if !this.panel.filters {
                            this.panel.filter = Filter::All;
                            this.panel.reset_scope();
                        }
                        this.revealed = None;
                        cx.notify();
                    })),
            );
        let mut head = v_flex().w_full().flex_none().child(group);
        if let Some(editor) = self.rename_editor(cx) {
            head = head.child(editor);
        }
        if show {
            let mut tabs = h_flex().px_1().w_full().justify_between().items_center();
            for (filter, name) in [
                (Filter::All, "All"),
                (Filter::Unread, "Unread"),
                (Filter::Groups, "Groups"),
                (Filter::Bots, "Bots"),
            ] {
                let active = self.panel.filter == filter;
                tabs = tabs.child(
                    div()
                        .id(name)
                        .cursor_pointer()
                        .rounded_full()
                        .px_2()
                        .py_1()
                        .text_size(rems(0.82))
                        .when(active, |v| {
                            v.bg(cx.theme().accent)
                                .text_color(cx.theme().accent_foreground)
                        })
                        .hover(|v| v.bg(cx.theme().secondary))
                        .child(name)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.panel.filter = filter;
                            this.revealed = None;
                            cx.notify()
                        })),
                );
            }
            head = head.child(tabs).child(self.scope_bar(cx));
        }
        let query = self.panel.search.read(cx).value();
        let query = query.trim();
        if query.starts_with('!') {
            let picker = self.picker.read(cx);
            let found = picker.conversations(cx).into_iter()
                .find(|r| r.room.as_deref() == Some(query));
            if let Some(row) = found {
                let hidden = self.panel.local.get(&row.visibility_key()).is_some_and(|pref| pref.hidden);
                if hidden != (self.panel.filter == Filter::Hidden) {
                    head = head.child(Button::new("locate-room")
                        .ghost()
                        .label(if hidden { "Show in Hidden chats" } else { "Show in All" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.panel.filter = if hidden { Filter::Hidden } else { Filter::All };
                            this.revealed = None;
                            cx.notify();
                        })));
                }
            } else {
                let info = crate::matrix_entity(&rooms, cx)
                    .map(|m| m.read(cx).snapshot.user_id.clone())
                    .filter(|u| !u.is_empty())
                    .map_or_else(|| "Connect your Matrix account to find this room.".to_owned(),
                        |owner| format!("Room missing from {owner}’s synced chats. Check the account and room ID."));
                head = head.child(div().px_2().text_sm().child(info));
            }
        } else if !query.is_empty() && crate::room_inbox(&rooms, cx).is_some() {
            head = head.child(
                Button::new("search-messages")
                    .ghost()
                    .label("Search all messages")
                    .on_click(cx.listener(|this, _, w, cx| this.search_history(w, cx))),
            );
        }
        if let Some(line) = &self.panel.notice {
            head = head.child(
                h_flex()
                    .px_2()
                    .child(div().flex_1().text_sm().child(line.clone()))
                    .child(
                        Button::new("dismiss-chat-notice")
                            .ghost()
                            .label("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.panel.notice = None;
                                cx.notify()
                            })),
                    ),
            );
        }
        head.into_any_element()
    }
}

use gpui_kit::component::menu::{DropdownMenu, PopupMenu};

#[derive(Clone)]
pub(super) enum Action {
    Mute,
    Read,
    Pin,
    Avatar,
    ImageDraft,
    Reset,
    Hide,
    Delete,
    Low,
    Tag,
    Space(String, String),
}

fn option(
    title: &str,
    side: &WeakEntity<ConversationSidebar>,
    row: &Conversation,
    op: Action,
) -> PopupMenuItem {
    let (side, row) = (side.clone(), row.clone());
    PopupMenuItem::new(title.to_string()).on_click(move |_, w, cx| {
        _ = side.update(cx, |s, cx| s.start(row.clone(), op.clone(), w, cx));
    })
}

pub(super) fn visibility(
    side: &WeakEntity<ConversationSidebar>, row: &Conversation,
) -> PopupMenuItem {
    let title = if row.facts.hidden { "Show in chat list" } else { "Hide from chat list" };
    option(title, side, row, Action::Hide)
}

pub(super) fn context(
    mut menu: PopupMenu,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
    side: &WeakEntity<ConversationSidebar>,
    row: &Conversation,
    generated: bool,
    places: Vec<(String, String)>,
) -> PopupMenu {
    use self::Action::*;
    let f = &row.facts;
    for (title, action) in [
        (if f.muted { "Unmute chat" } else { "Mute chat" }, Mute),
        (
            if f.unread {
                "Mark as read"
            } else {
                "Mark as unread"
            },
            Read,
        ),
        (if row.pinned { "Unpin" } else { "Pin" }, Pin),
        ("Generate image for avatar", Avatar),
        (
            if f.hidden {
                "Show in chat list"
            } else {
                "Hide from chat list"
            },
            Hide,
        ),
        ("Delete…", Delete),
    ] {
        menu = menu.item(option(title, side, row, action));
    }
    if !f.hidden && !f.bot
        && let Some(room) = row.room.as_deref()
        && let Some(list) = side.upgrade()
        && let Some(app) = crate::matrix_entity(&list.read(cx).picker.read(cx).rooms, cx)
        && app.read(cx).snapshot.user_id == row.owner
        && let Some(other) = other_dm(room, &app.read(cx).snapshot.rooms)
    {
        let key = format!("matrix/{}/{}", row.owner, other.id);
        if !list.read(cx).panel.local.get(&key).is_some_and(|pref| pref.hidden) {
            let side = side.clone();
            menu = menu.item(PopupMenuItem::new("Keep this DM and hide the other").on_click(
                move |_, _, cx| {
                    let _ = side.update(cx, |s, cx| {
                        s.panel.local.entry(key.clone()).or_default().hidden = true;
                        s.save(cx);
                    });
                },
            ));
        }
    }
    let (weak, chat) = (side.clone(), row.clone());
    menu.submenu("More", w, cx, move |mut sub, w, cx| {
        sub = sub
            .item(option(
                if chat.facts.low {
                    "Remove low priority"
                } else {
                    "Set low priority"
                },
                &weak,
                &chat,
                Low,
            ))
            .item(option("Add tag…", &weak, &chat, Tag));
        if generated {
            sub = sub.item(option("Restore original avatar", &weak, &chat, Reset));
        }
        sub = sub.item(option("Draft an AI image…", &weak, &chat, ImageDraft));
        if chat.room.is_some() && places.is_empty() {
            sub = sub.item(PopupMenuItem::new("Add to space").disabled(true));
        } else if chat.room.is_some() {
            let (weak, chat, places) = (weak.clone(), chat.clone(), places.clone());
            sub = sub.submenu("Add to space", w, cx, move |mut entries, _, _| {
                for (name, id) in &places {
                    entries =
                        entries.item(option(name, &weak, &chat, Space(id.clone(), name.clone())));
                }
                entries
            });
        }
        sub
    })
}

impl Panel {
    pub fn has_art(&self, row: &Conversation) -> bool {
        self.local.get(&row.key()).and_then(|p| p.art).is_some()
    }

    pub fn generated(&self, row: &Conversation) -> Option<Div> {
        let seed = self.local.get(&row.key())?.art?;
        let mut state = seed;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state >> 24
        };
        let palette = [0x285aac, 0x9e3888, 0x027765, 0x546acf, 0x823fc8, 0xad5223];
        let base = palette[random() as usize % palette.len()];
        let sun = 11. + (random() % 14) as f32;
        let ridge = (random() % 7) as f32;
        Some(
            div()
                .relative()
                .size(px(36.))
                .rounded_full()
                .overflow_hidden()
                .bg(rgb(base))
                .child(
                    div()
                        .absolute()
                        .left(px(sun - 5.))
                        .top(px(4. + (random() % 7) as f32))
                        .size(px(10.))
                        .rounded_full()
                        .bg(rgb(0xffedab)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(5. + ridge))
                        .top(px(11.))
                        .size(px(19.))
                        .rounded_full()
                        .bg(rgba(0xe4fbff88)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(15. - ridge))
                        .top(px(17.))
                        .size(px(16.))
                        .rounded_full()
                        .bg(rgba(0x041c49a8)),
                ),
        )
    }
}

impl ConversationSidebar {
    pub(super) fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let grouped = self.panel.grouped();
        if let Some(bar) = self.selection_bar(cx) {
            return bar;
        }
        let weak = cx.weak_entity();
        let hidden = self.panel.filter == Filter::Hidden;
        h_flex()
            .w_full()
            .justify_between()
            .px_2()
            .py_1()
            .child(
                Button::new("find-conversations")
                    .ghost()
                    .label(if hidden {
                        "Back to chats"
                    } else {
                        "Find conversations"
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if hidden {
                            this.panel.filter = Filter::All;
                            cx.notify();
                            return;
                        }
                        (this.reveal)(SpaceTarget::Find, w, cx);
                        this.find(cx);
                    })),
            )
            .child(self.select_button(cx))
            .child(
                Button::new("workspace-menu")
                    .ghost()
                    .label("…")
                    .tooltip("Chat list options")
                    .dropdown_menu(move |m, _, _| {
                        let side = weak.clone();
                        let more = weak.clone();
                        let layout = weak.clone();
                        m.item(
                            PopupMenuItem::new(if grouped { "Show individual conversations" }
                                else { "Group by Space" }).on_click(move |_, _, cx| {
                                _ = layout.update(cx, |s, cx| {
                                    s.set_grouping(!grouped, cx);
                                })
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Hidden chats").on_click(move |_, w, cx| {
                                _ = side.update(cx, |s, cx| {
                                    s.panel.filter = Filter::Hidden;
                                    s.panel.reset_scope();
                                    s.panel.filters = false;
                                    s.panel.pending = None;
                                    s.panel.search.update(cx, |v, cx| v.set_value("", w, cx));
                                    cx.notify()
                                })
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Run command…").on_click(move |_, w, cx| {
                                _ = more
                                    .update(cx, |s, cx| (s.reveal)(SpaceTarget::Commands, w, cx));
                            }),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn inline_editor(
        &self,
        row: &Conversation,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (pending, op) = self.panel.pending.as_ref()?;
        if row.key() != pending.key() {
            return None;
        }
        let mut block = v_flex()
            .p_2()
            .gap_1()
            .rounded_md()
            .bg(cx.theme().secondary)
            .text_sm();
        let label = match op {
            Action::Tag => {
                block = block.child(Input::new(&self.panel.tag).aria_label("Tag name"));
                "Add tag"
            }
            Action::Delete => {
                block = block.child(if row.room.is_some() {
                    "Leave and forget this room? Other members keep their history."
                } else {
                    "Remove this saved chat? The session and files stay on the host."
                });
                "Delete"
            }
            Action::Space(_, name) => {
                block = block.child(format!(
                    "List this room in {name}? Space members can see the listing."
                ));
                "Add to space"
            }
            _ => return None,
        };
        Some(
            block
                .child(
                    h_flex()
                        .gap_1()
                        .child(Button::new("cancel-row").ghost().label("Cancel").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.panel.pending = None;
                                cx.notify()
                            }),
                        ))
                        .child(
                            Button::new("confirm-row")
                                .label(label)
                                .on_click(cx.listener(|s, _, w, cx| s.confirm(w, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn start(&mut self, row: Conversation, op: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.panel.notice = None;
        if matches!(op, Action::ImageDraft) {
            let picker = self.picker.read(cx);
            if let Some(bot) = crate::draft::image_agent(&picker.helper, &row.owner) {
                (self.reveal)(SpaceTarget::ImageDraft(bot), w, cx);
            } else {
                self.panel.notice =
                    Some("Connect a Matrix account with an image agent to draft a prompt.".into());
            }
            cx.notify();
            return;
        }
        let confirm = matches!(op, Action::Delete | Action::Tag | Action::Space(..));
        if matches!(op, Action::Tag) {
            self.panel.tag.update(cx, |i, cx| i.set_value("", w, cx));
            self.panel.tag.read(cx).focus_handle(cx).focus(w, cx);
        }
        self.panel.pending = Some((row, op));
        if !confirm {
            self.confirm(w, cx)
        }
        cx.notify()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = persist(&self.panel.local) {
            self.panel.notice = Some(format!("Couldn’t save chat settings. {e}"))
        }
        cx.notify();
    }

    pub(super) fn clear_local_unread(&mut self, row: &Conversation, cx: &mut Context<Self>) {
        if row.room.is_none() && row.facts.unread {
            self.panel.local.entry(row.key()).or_default().unread = false;
            self.save(cx);
        }
    }

    fn confirm(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use self::Action::*;
        let Some((row, op)) = self.panel.pending.take() else {
            return;
        };
        cx.notify();
        let tag = self
            .panel
            .tag
            .read(cx)
            .value()
            .trim()
            .trim_start_matches("u.")
            .to_owned();
        if matches!(op, Tag)
            && (tag.is_empty() || tag.len() > 80 || tag.chars().any(char::is_control))
        {
            self.panel.pending = Some((row, op));
            self.panel.notice = Some("Enter a short tag name.".into());
            return;
        }
        if let Some(id) = row.room.clone()
            && !matches!(op, Hide | Avatar | Reset)
        {
            use twayblade_core::notifications::{RoomMode, RuleChange};
            let rooms = self.picker.read(cx).rooms.clone();
            let Some(app) = crate::matrix_entity(&rooms, cx).filter(|a| {
                a.read(cx).snapshot.user_id == row.owner
                    && a.read(cx).snapshot.rooms.iter().any(|r| r.id == id)
            }) else {
                self.panel.notice = Some("Reopen this chat with its Matrix account.".into());
                return;
            };
            let weak = cx.weak_entity();
            app.update(cx, |a, cx| {
                let instance = a.snapshot.account_instance;
                match &op {
                    Pin => a.set_favourite(id, !row.pinned, w, cx),
                    Low => a.set_archived(id, !row.facts.low, w, cx),
                    Mute => a.change_notification_rule(
                        RuleChange::Room(
                            id,
                            if row.facts.muted {
                                RoomMode::Default
                            } else {
                                RoomMode::Mute
                            },
                        ),
                        w,
                        cx,
                    ),
                    Read if !row.facts.unread => a.set_unread(id, w, cx),
                    _ if a.preview => {
                        if matches!(op, Read)
                            && let Some(r) = a.snapshot.rooms.iter_mut().find(|r| r.id == id)
                        {
                            r.unread = 0;
                            r.mentions = 0
                        }
                        if matches!(op, Delete) {
                            a.snapshot.rooms.retain(|r| r.id != id)
                        }
                        cx.notify();
                        w.defer(cx, move |w, cx| {
                            _ = weak.update(cx, |s, cx| s.finish(row, op, tag, w, cx));
                        });
                    }
                    _ => {
                        let (change, label) = (op.clone(), tag.clone());
                        a.job(
                            w,
                            cx,
                            move |b| match change {
                                Tag => b.add_user_tag(instance, &id, &label),
                                Space(space, _) => b.add_existing_child(instance, &id, &space),
                                Delete => b.remove_conversation(instance, &id),
                                Read => b.read_room(instance, id, None),
                                _ => unreachable!(),
                            },
                            move |a, result, w, cx| {
                                if instance != a.snapshot.account_instance {
                                    return;
                                }
                                w.defer(cx, move |w, cx| {
                                    _ = weak.update(cx, |s, cx| match result {
                                        Ok(()) => s.finish(row, op, tag, w, cx),
                                        Err(e) => {
                                            s.panel.notice = Some(e.to_string());
                                            cx.notify()
                                        }
                                    });
                                });
                            },
                        );
                    }
                }
            });
        } else {
            self.finish(row, op, tag, w, cx)
        }
    }

    fn finish(
        &mut self,
        row: Conversation,
        op: Action,
        tag: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use self::Action::*;
        let key = if matches!(op, Hide) { row.visibility_key() } else { row.key() };
        let prefs = self.panel.local.entry(key.clone()).or_default();
        let mut close = false;
        match op {
            Pin => {
                prefs.pinned = !row.pinned;
                if prefs.pinned {
                    prefs.low = false
                }
            }
            Read => prefs.unread = !row.facts.unread,
            Mute => prefs.muted = !row.facts.muted,
            Low => {
                prefs.low = !row.facts.low;
                if prefs.low {
                    prefs.pinned = false
                }
            }
            Tag => {
                if !prefs.tags.contains(&tag) {
                    prefs.tags.push(tag)
                }
            }
            Avatar => {
                prefs.art = Some(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .subsec_nanos(),
                )
            }
            Reset => prefs.art = None,
            ImageDraft => return,
            Hide => prefs.hidden = !row.facts.hidden,
            Delete => {
                if let Some(s) = &row.session
                    && let Some(path) = saved_chats::path()
                {
                    match saved_chats::remove(&path, s) {
                        Ok(rows) => self.picker.update(cx, |p, cx| {
                            p.opened = rows;
                            p.install(cx);
                            cx.notify()
                        }),
                        Err(e) => {
                            self.panel.notice =
                                Some(format!("Couldn’t remove the saved session. {e}"));
                            cx.notify();
                            return;
                        }
                    }
                }
                self.panel.local.remove(&key);
                close = true;
            }
            Space(..) => self.panel.notice = Some("Added to Matrix space.".into()),
        }
        if close {
            let reveal = self.reveal.clone();
            w.defer(cx, move |w, cx| reveal(SpaceTarget::Close(key), w, cx));
        }
        self.save(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentActivity, ChatSpace, Conversation, Facts, Filter, Local, NativeSession,
        group_by_space, merge_shortcuts, order_rows, selected_row};

    fn terminal(key: &str, time: i64) -> Conversation {
        Conversation {
            space: Some(key.into()), activity: None, facts: Facts::default(),
            title: key.into(), time, pinned: false, owner: String::new(),
            room: None, session: None,
        }
    }

    #[test]
    fn only_pair_explicit_dms_with_the_same_full_matrix_user_id() {
        let dm = |id: &str, peer: &str| crate::backend::Room {
            id: id.into(), name: "Sam".into(), direct: true,
            partner: Some(peer.into()), ..Default::default()
        };
        let mut rooms = vec![dm("original","@sam:one.test"), dm("same-name","@sam:two.test")];
        assert!(super::other_dm("original", &rooms).is_none());
        rooms.push(dm("extra","@sam:one.test"));
        assert_eq!(super::other_dm("original", &rooms).unwrap().id, "extra");
        rooms[2].direct = false;
        assert!(super::other_dm("original", &rooms).is_none());
        rooms[2].direct = true;
        rooms.push(dm("third","@sam:one.test"));
        assert!(super::other_dm("original", &rooms).is_none());
    }

    #[test]
    fn activity_moves_the_row_while_focus_stays_on_the_same_tab() {
        for grouped in [false, true] {
            for (key, time, status) in [
                ("terminal/p3", 1, "idle"),
                ("terminal/p3", 11, "working"),
                ("matrix/@user:test/!a:test", 13, "working"),
                ("matrix/@user:test/!a:test", 15, "done"),
            ] {
                let mut tab = terminal("terminal/p3", time);
                if key.starts_with("matrix/") {
                    tab.space = None;
                    tab.room = Some("!a:test".into());
                    tab.owner = "@user:test".into();
                }
                tab.activity = Some(AgentActivity {
                    program: "codex".into(), machine: None, status, changed_ms: time,
                });
                let spaces = [ChatSpace {
                    name:"Work".into(), id:"sp1".into(), active:true, machine:None,
                    keys:vec!["terminal/p1".into(), key.into()],
                }];
                let mut rows = vec![terminal("sp2", 8), terminal("terminal/p1", 3), tab];
                if grouped { group_by_space(&mut rows, &spaces); }
                order_rows(&mut rows);
                assert_eq!(rows.len(), if grouped {2} else {3});
                let working_space = status == "working";
                let index = if time > 8 { 0 } else { rows.len() - 1 };
                assert_eq!(selected_row(&rows, &spaces, Some(key)), Some(index));
                let selected = &rows[index];
                if working_space { assert_eq!(selected.section(), 1); }
                assert_eq!(selected.key(), if grouped {"sp1"} else {key});
                assert_eq!(selected.time, if grouped {time.max(3)} else {time});
                assert_eq!(selected.active_turn(), status == "working");
            }
        }
    }

    #[test]
    fn a_working_sibling_is_visible_even_when_the_focused_tab_is_idle() {
        let spaces = [ChatSpace {
            name: "Project".into(), id: "sp1".into(), active: true, machine: None,
            keys: vec!["terminal/p1".into(), "terminal/p2".into()],
        }];
        for pinned in [false, true] {
            let mut active = terminal("terminal/p2", 2);
            active.activity = Some(AgentActivity {
                program: "codex".into(), machine: None, status: "working", changed_ms: 2,
            });
            let mut idle = terminal("terminal/p1", 8);
            idle.pinned = pinned;
            let mut rows = vec![active, idle, terminal("terminal/p3", 12)];
            group_by_space(&mut rows, &spaces);
            order_rows(&mut rows);
            assert_eq!(rows[0].key(), "sp1");
            assert!(rows[0].active_turn());
            assert_eq!(rows[0].section(), if pinned { 0 } else { 1 });
        }
    }

    #[test]
    fn a_linked_room_contributes_metadata_without_changing_the_live_chat_target() {
        let mut room = terminal("room", 42);
        room.space = None;
        room.owner = "@me:test".into();
        room.room = Some("!one:test".into());
        room.pinned = true;
        let mut unrelated = terminal("other", 45);
        unrelated.space = None;
        unrelated.owner = "@other:test".into();
        unrelated.room = room.room.clone();
        let aliases = std::collections::HashMap::from([
            (room.key(), "terminal/p1".to_string()),
        ]);
        let mut rows = vec![room, unrelated, terminal("terminal/p1", 5)];
        merge_shortcuts(&mut rows, &aliases);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key(), "matrix/@other:test/!one:test");
        assert_eq!(rows[1].room.as_deref(), Some("!one:test"));
        assert_eq!(rows[1].time, 42);
        assert!(rows[1].pinned);
        assert_eq!(rows[1].target(), crate::SpaceTarget::Other("terminal/p1".into()));
    }

    #[test]
    fn saved_shortcuts_only_collapse_for_the_exact_host_and_existing_target() {
        let saved = |host: &str| {
            let mut row = terminal("alias", 0);
            row.space = None;
            row.session = Some(NativeSession {
                machine:Some(host.into()), id:"abc".into(), native_id:"uuid".into(),
                title:"Title".into(), provider:"codex".into(), helper:"/tmp/helper".into(),
            });
            row
        };
        let aliases = std::collections::HashMap::from([
            (saved("host").key(), "terminal/p1".to_string()),
        ]);
        let mut linked = saved("host");
        linked.owner = "@me:test".into();
        linked.room = Some("!shared:test".into());
        assert_eq!(linked.target(), crate::SpaceTarget::Chat {
            key: "native/host/abc".into(), title: linked.title.clone(),
            linked_room: Some("matrix/@me:test/!shared:test".into()),
            placement: crate::ChatPlacement::Existing,
        });
        let mut rows = vec![saved("host"), saved("another")];
        merge_shortcuts(&mut rows, &aliases);
        assert_eq!(rows.len(), 2);
        rows.push(terminal("terminal/p1", 0));
        merge_shortcuts(&mut rows, &aliases);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key(), saved("another").key());
        assert_eq!(rows[1].key(), "terminal/p1");
        let mut second = terminal("terminal/p2", 5);
        second.facts.visibility_id = Some(saved("host").key());
        rows.push(second);
        merge_shortcuts(&mut rows, &aliases);
        assert_eq!(rows.len(), 2, "a second pane for the same host session is a shortcut");
    }

    #[test]
    fn find_a_renamed_dm_by_room_id_peer_or_display_name() {
        let room = crate::backend::Room {
            id: "!SampleAB_2:example.org".into(),
            name: "Road trip".into(),
            direct: true,
            partner: Some("@ab:example.org".into()),
            peer_name: Some("Jamie Fox".into()),
            ..Default::default()
        };
        for q in ["!sampleab_2:example.org", "jamie", "@ab:example.org"] {
            assert!(super::matches_room(&room, q));
        }
        assert!(!super::matches_room(&room, "unrelated"));
    }
    #[test]
    fn hidden_chats_only_appear_in_the_recovery_list() {
        let mut data = Facts {
            unread: true,
            bot: true,
            ..Default::default()
        };
        assert!(data.visible(Filter::Bots) && data.visible(Filter::Unread));
        assert!(!data.visible(Filter::Groups) && !data.visible(Filter::Hidden));
        data.hidden = true;
        assert!(
            [Filter::All, Filter::Unread, Filter::Bots, Filter::Groups]
                .into_iter()
                .all(|f| !data.visible(f))
        );
        assert!(data.visible(Filter::Hidden));
    }

    #[test]
    fn grouping_preserves_unassigned_dms_and_picks_the_active_tab_for_the_space() {
        use super::SpaceTarget;
        let row = |key: &str| Conversation {
            space: Some(key.into()), activity: None, facts: Facts::default(), title: key.into(),
            time: 10, pinned: false, owner: String::new(), room: None, session: None,
        };
        let mut rows = vec![row("terminal/p1"), row("terminal/p2"), row("dm")];
        rows[0].facts.unread = true;
        rows[1].time = 30;
        rows[2].space = None;
        rows[2].room = Some("!abc:test".into());
        rows[2].owner = "@me:test".into();
        group_by_space(&mut rows, &[ChatSpace {
            id:"s1".into(), name:"Project".into(), machine:None, active:true,
            keys:vec!["terminal/p1".into(),"terminal/p2".into()],
        }]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key(), "matrix/@me:test/!abc:test");
        assert_eq!(rows[1].target(), SpaceTarget::Other("s1".into()));
        assert_eq!(rows[1].time, 30);
        assert!(rows[1].facts.unread);
    }

    #[test]
    fn saved_row_preferences_round_trip_without_transcripts() {
        let local = Local {
            pinned: true,
            by_space: true,
            inactive_days: Some(90),
            art: Some(0),
            tags: vec!["Review".into()],
            ..Default::default()
        };
        let json = serde_json::to_string(&local).unwrap();
        let parsed: Local = serde_json::from_str(&json).unwrap();
        assert!(parsed.by_space && parsed.pinned && !parsed.low && parsed.art == Some(0));
        assert_eq!(parsed.tags, vec!["Review"]);
        assert_eq!(parsed.inactive_days, Some(90));
        assert_eq!(serde_json::from_str::<Local>("{}").unwrap().inactive_days, None);
        assert!(!serde_json::from_str::<Local>("{}").unwrap().hidden);
    }
}
