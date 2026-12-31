//! Mount the Matrix client in a GPUI window owned by another native component.
#![recursion_limit = "512"]
extern crate gpui_kit as gpui;
mod app;
mod backend;
mod composer_format;
mod draft;
mod hosted;
mod model;
mod preferences;
mod saved_chats;
mod session_picker;
mod shortcuts;
#[cfg(all(test, feature = "capture"))]
mod tests;
mod theme;
mod ui;

pub use gpui_kit::assets::AllAssets;
use gpui_kit::*;
pub use hosted::{RoomBinding, TerminalFactory};
pub use session_picker::{ConversationSidebar, room_terminal_button};
pub use session_picker::AgentActivity;
pub use session_picker::session_picker;
pub use session_picker::{ChatPlacement, ChatSpace, SpaceTarget, set_terminal_route, terminal_bar};
pub use ui::native::{NativeSession, attached_session, terminal_events};
pub use session_picker::{AgentAction, ChatDetails, Mirror, PaneView, session_helper};

/// An account switch invalidates outstanding lookups, even for the same user.
pub fn matrix_account(view: &AnyView, cx: &App) -> Option<(String, u128)> {
    let entity = matrix_entity(view, cx)?;
    let s = &entity.read(cx).snapshot;
    (s.session_state == twayblade_core::auth::SessionState::Active && !s.user_id.is_empty())
        .then(|| (s.user_id.clone(), s.account_instance))
}

pub fn linked_room_available(view: &AnyView, owner: &str, room: &str, selected: bool, cx: &App) -> bool {
    let Some(entity) = matrix_entity(view, cx) else { return false };
    let app = entity.read(cx);
    let s = &app.snapshot;
    s.session_state == twayblade_core::auth::SessionState::Active
        && s.user_id == owner
        && s.rooms.iter().any(|r| r.id == room && !r.is_space && r.encrypted)
        && (!selected || (app.navigation.selected_room.as_deref() == Some(room)
            && app.host.as_ref().is_none_or(|h| h.selected_workspace.is_none())))
}

pub fn open_linked_room(view: &AnyView, owner: &str, room: &str, w: &mut Window, cx: &mut App) -> bool {
    linked_room_available(view, owner, room, false, cx) && show_room(view, owner, room, true, w, cx)
}

/// Called only after the desktop confirms a unique, current whole-room
/// binding and opens its native Chat. Selection and background tabs skip it.
pub fn read_linked_chat(view: &AnyView, owner: &str, room: &str, w: &Window, cx: &mut App) {
    if !w.is_window_active() || !linked_room_available(view, owner, room, false, cx) {
        return;
    }
    let Some(entity) = matrix_entity(view, cx) else { return };
    entity.update(cx, |app, cx| {
        let snapshot = &app.snapshot;
        let Some(row) = snapshot.rooms.iter().find(|r| r.id == room) else { return };
        if row.unread == 0 && row.mentions == 0 { return; }
        let Some(event) = row.latest_event_id.clone() else { return };
        let instance = snapshot.account_instance;
        let id = row.id.clone();
        app.job(w, cx,
            move |backend| backend.read_room(instance, id, Some(event)),
            move |app, result, _, _| {
                if app.snapshot.account_instance == instance && let Err(error) = result {
                    app.status = error.to_string();
                }
            });
    });
}

pub fn attached_chat(
    provider: String,
    pane: String,
    title: String,
    compose: ui::native::Compose,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| {
        let mut chat = app::MatrixApp::new_surface(false, false, false, true, window, cx);
        // This surface is local to the pane. It has no session helper or Matrix binding.
        let session = NativeSession {
            id: pane, native_id: String::new(), provider, title,
            machine: None, helper: Default::default(),
        };
        chat.initialize_native(session, None, window, cx);
        chat.attach_composer(compose);
        chat
    }).into()
}

pub fn prepare_avatar_draft(view:&AnyView,key:String,agent:String,cx:&mut App){
    if let Ok(picker)=view.clone().downcast::<session_picker::SessionPicker>(){
        picker.update(cx,|p,_|p.image_draft=Some((key,agent)));
    }
}

pub fn connect_matrix(view: &AnyView, cx: &mut App) {
    if let Ok(picker) = view.clone().downcast::<session_picker::SessionPicker>() {
        picker.update(cx, |p, cx| p.connect(cx));
    }
}

pub fn set_settings_route(route: std::rc::Rc<dyn Fn(String, &mut App)>, cx: &mut App) {
    cx.set_global(ui::settings::SettingsRoute(route));
}

pub fn settings_panel(
    rooms: &AnyView,
    section: &str,
    w: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    use ui::settings::Section;
    let app = matrix_entity(rooms, cx)?;
    let section = Section::ALL
        .into_iter()
        .find(|s| s.label() == section)
        .unwrap_or(Section::Account);
    Some(app::MatrixApp::embedded_settings(app, section, w, cx))
}
pub fn release_settings(rooms: &AnyView, w: &mut Window, cx: &mut App) -> bool {
    matrix_entity(rooms, cx).is_none_or(|app| app.update(cx, |a, cx| a.release_settings(w, cx)))
}
fn matrix_entity(view: &AnyView, cx: &App) -> Option<Entity<app::MatrixApp>> {
    if let Ok(chat) = view.clone().downcast::<app::MatrixApp>() {
        return Some(chat);
    }
    view.clone()
        .downcast::<DeferredRooms>()
        .ok()?
        .read(cx)
        .view
        .as_ref()?
        .clone()
        .downcast()
        .ok()
}
/// Client-drawn window controls occupy the right end of the first header.
/// The system frame and multi-tab layout already provide their own controls.
pub fn set_caption_inset(rooms: &AnyView, picker: Option<&AnyView>, width: Pixels, cx: &mut App) {
    // A local chat can run before a Matrix account is even loaded.
    if let Some(view) = picker
        && let Ok(picker) = view.clone().downcast::<session_picker::SessionPicker>()
        && picker.read(cx).caption_inset != width
    {
        picker.update(cx, |p, cx| {
            p.caption_inset = width;
            cx.notify();
        });
    }
    if let Some(chat) = matrix_entity(rooms, cx)
        && chat.read(cx).caption_inset != width
    {
        chat.update(cx, |app, cx| {
            app.caption_inset = width;
            cx.notify();
        });
    }
}

fn room_inbox(view: &AnyView, cx: &App) -> Option<(String, Vec<backend::Room>)> {
    let entity = matrix_entity(view, cx)?;
    let app = entity.read(cx);
    let snapshot = &app.snapshot;
    (!snapshot.user_id.is_empty()
        && snapshot.session_state == twayblade_core::auth::SessionState::Active)
        .then(|| {
            (
                snapshot.user_id.clone(),
                snapshot
                    .rooms
                    .iter()
                    .filter(|r| !r.is_space)
                    .map(|r| {
                        let mut entry = r.clone();
                        entry.latest_timestamp_ms = entry.latest_timestamp_ms.max(
                            snapshot
                                .activity_previews
                                .get(&r.id)
                                .and_then(|p| u64::try_from(p.timestamp_ms).ok()),
                        );
                        entry
                    })
                    .collect(),
            )
        })
}
fn show_room(
    view: &AnyView,
    owner: &str,
    id: &str,
    encrypted: bool,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(entity) = matrix_entity(view, cx) else {
        return false;
    };
    entity.update(cx, |app, cx| {
        if app.snapshot.user_id != owner
            || !app
                .snapshot
                .rooms
                .iter()
                .any(|r| r.id == id && !r.is_space && (!encrypted || r.encrypted))
        {
            return false;
        }
        app.select_room(id.to_owned(), w, cx);
        true
    })
}
pub fn workspace_name(view: &AnyView, name: Option<(String, String)>, cx: &mut App) {
    if let Ok(picker) = view.clone().downcast::<session_picker::SessionPicker>() {
        picker.update(cx, |p, cx| p.workspace_name(name, cx));
    }
}
pub(crate) const APP_ID: &str = "ai.cornball.cerebro";

pub fn chat_focus(view: &AnyView, cx: &App) -> Option<FocusHandle> {
    if let Ok(rooms) = view.clone().downcast::<DeferredRooms>() {
        return rooms.read(cx).view.as_ref().and_then(|v| chat_focus(v, cx));
    }
    if let Ok(picker) = view.clone().downcast::<session_picker::SessionPicker>() {
        return picker.read(cx).focus(cx);
    }
    let entity = view.clone().downcast::<app::MatrixApp>().ok()?;
    let chat = entity.read(cx);
    if let Some((_, view)) = chat
        .host
        .as_ref()
        .and_then(|h| h.selected_workspace.as_ref())
    {
        return chat_focus(view, cx);
    }
    if let Some((_, focus)) = chat.native.as_ref().and_then(|n| n.pane.as_ref()) {
        return Some(focus.clone());
    }
    if let Some(host) = &chat.host
        && host.pane.is_some()
    {
        return host.pane_focus.clone();
    }
    if let Some(thread) = &chat.thread {
        return Some(thread.composer.read(cx).focus_handle(cx));
    }
    if chat.native.is_some() || chat.composer_shown() {
        return Some(chat.composer.read(cx).focus_handle(cx));
    }
    if chat.fresh.active {
        return Some(chat.fresh.input.read(cx).focus_handle(cx));
    }
    Some(chat.focus.clone())
}
pub fn native_view(
    session: NativeSession,
    terminal: Option<TerminalFactory>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| {
        let mut chat = app::MatrixApp::new_surface(false, false, false, true, window, cx);
        chat.initialize_native(session, terminal, window, cx);
        chat
    })
    .into()
}

pub fn initialize(cx: &mut App) {
    gpui_kit::init(cx);
    gpui_kit::component::Theme::sync_system_appearance(None, cx);
    theme::apply(cx);
    cx.bind_keys(shortcuts::embedded_bindings());
}

pub fn has_matrix_account() -> bool {
    twayblade_core::auth::saved_accounts().is_ok_and(|accounts| !accounts.is_empty())
}

struct DeferredRooms {
    workspace: Vec<hosted::WorkspaceRow>,
    terminal: Option<(RoomBinding, TerminalFactory)>,
    view: Option<AnyView>,
}

impl Render for DeferredRooms {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.view.is_none() {
            let view = build_rooms(false, self.terminal.take(), window, cx);
            install_workspace(&view, std::mem::take(&mut self.workspace), cx);
            self.view = Some(view);
            cx.notify();
        }
        self.view.as_ref().unwrap().clone()
    }
}

pub fn chat_view(
    preview: bool,
    start_matrix: bool,
    terminal: Option<(RoomBinding, TerminalFactory)>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    if start_matrix {
        return build_rooms(preview, terminal, window, cx);
    }
    cx.new(|_| DeferredRooms {
        terminal,
        view: None,
        workspace: vec![],
    })
    .into()
}

fn install_workspace(rooms: &AnyView, rows: Vec<hosted::WorkspaceRow>, cx: &mut App) {
    if let Some(entity) = matrix_entity(rooms, cx) {
        entity.update(cx, |app, cx| {
            if let Some(h) = &mut app.host {
                h.workspace = rows;
                cx.notify();
            }
        });
    } else if let Ok(deferred) = rooms.clone().downcast::<DeferredRooms>() {
        deferred.update(cx, |d, _| d.workspace = rows);
    }
}

fn build_rooms(
    preview: bool,
    terminal: Option<(RoomBinding, TerminalFactory)>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    model::set_showcase(preview);
    let chat = cx.new(|cx| {
        let mut chat = app::MatrixApp::new(preview, false, false, window, cx);
        chat.host = Some(hosted::Host::new(terminal));
        if preview {
            model::herdr_sample(&mut chat.snapshot);
            chat.groups = model::grouped(&chat.snapshot.messages);
            chat.scroller
                .update(cx, |list, cx| list.reset(chat.groups.len(), cx));
            chat.status.clear();
        }
        chat
    });
    chat.into()
}
