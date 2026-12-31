//! The interface. This module renders the window (space rail → sidebar →
//! conversation → optional panel) and holds shared layout helpers; each area
//! lives in its own submodule. Controls whose feature does not exist yet are
//! omitted rather than faked.

// Areas of the main window.
mod activity;
pub(crate) use activity::preview_line as workspace_preview;
mod agent_cards;
pub(crate) mod fresh_chat;
pub(crate) mod native;
mod chrome;
#[cfg(all(test, feature = "capture"))]
pub(crate) use chrome::account_label;
pub(crate) mod avatar_crop;
pub(crate) mod avatar_viewer;
pub(crate) mod conversation;
pub(crate) mod explore;
pub(crate) mod mentions;
mod panels;
pub(crate) mod selection_bar;
mod sign_in;
pub(crate) mod spotlight;
mod timeline;

// Secondary windows, overlays and shared pieces.
pub(crate) mod attachments;
pub(crate) mod avatars;
pub(crate) mod call_layout;
pub(crate) mod calls;
pub(crate) mod editing;
pub(crate) mod emoji;
pub(crate) mod focus;
pub(crate) mod keyboard;
pub(crate) mod link_previews;
pub(crate) mod message_scroller;
pub(crate) mod motion;
pub(crate) mod polls;
pub(crate) mod read_receipts;
pub(crate) mod replying;
pub(crate) mod security;
pub(crate) mod settings;
pub(crate) mod space_home;
pub(crate) mod spaces;
pub(crate) mod stickers;
pub(crate) mod swipe_reply;
pub(crate) mod threads;
pub(crate) mod update_card;
pub(crate) mod viewer;
pub(crate) mod voice;

use crate::theme::scaled_px as px;

use crate::preferences::{ChatStyle, Density, Timestamps};
use crate::model::{day_of, local_time};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{
    bubble::{Bubble, BubbleContent, BubbleVariant},
    button::{Button, ButtonVariants},
    input::{Input, Textarea},
    message::MessageAlignment,
    text::TextView,
    *,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use self::message_scroller::MessageScroller;
use crate::{
    app::{
        CloseProfile, FindConversation, JoinSpace, MatrixApp, NewDirectMessage, NewRoom,
        ToggleDetails,
    },
    backend::{
        DeliveryState, Member, MemberRole, MembersState, MessageKind, ReplyTarget, Room,
        TimelineAction,
    },
    model,
    theme::{self, Palette},
};

const RAIL_WIDTH: f32 = 56.;
const DETAILS_WIDTH: f32 = 280.;
// Reserve a margin for sender alignment and the hover actions in each pane.
const BUBBLE_WIDTH_FRACTION: f32 = 0.86;
const MEMBER_ROW_HEIGHT: f32 = 30.;
/// Conversation and secondary toolbar row height.
pub(crate) const TOOLBAR_HEIGHT: f32 = 52.;
/// Clearance for the traffic lights at the left of the macOS toolbar.
const TRAFFIC_LIGHTS_WIDTH: f32 = 78.;
/// A new time marker appears after this much silence within a day.
const TIME_GAP_MS: i64 = 30 * 60 * 1000;

pub(crate) fn avatar(label: &str, fill: Hsla, size: f32, radius: f32, palette: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(radius))
        .bg(fill)
        .text_color(palette.on_avatar)
        .text_size(px((size * 0.4).max(10.)))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(label.to_owned())
}

/// Unread count as a quiet grey pill, like Mail's sidebar counts.
fn badge(count: u64, cx: &App) -> Div {
    badge_pill(cx).child(badge_text(count))
}

fn badge_pill(cx: &App) -> Div {
    div()
        .flex_none()
        .min_w(px(18.))
        .h(px(16.))
        .px(px(5.))
        .rounded(px(8.))
        .overflow_hidden()
        .bg(cx.theme().secondary)
        .text_color(cx.theme().muted_foreground)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
}

fn badge_text(count: u64) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// Whether a badge `key` showing `count` changed from a count already on
/// screen within the last moment, which is when its number rolls in.
fn count_changed(
    seen: &mut std::collections::HashMap<String, (u64, Option<std::time::Instant>)>,
    key: &str,
    count: u64,
    now: std::time::Instant,
) -> bool {
    const ROLLING: std::time::Duration = std::time::Duration::from_millis(400);
    match seen.get_mut(key) {
        // First sight (launch, a new room): no roll.
        None => {
            seen.insert(key.to_owned(), (count, None));
            false
        }
        Some((last, changed)) => {
            if *last != count {
                *last = count;
                *changed = Some(now);
            }
            changed.is_some_and(|at| now.duration_since(at) < ROLLING)
        }
    }
}

impl MatrixApp {
    /// A sidebar badge whose number rolls in when it changes (see
    /// `motion::roll_in`); under Reduce Motion it just changes.
    fn rolling_badge(&self, key: &str, count: u64, cx: &App) -> Div {
        let animate = !self.snapshot.reduce_motion
            && count_changed(
                &mut self.badge_counts.borrow_mut(),
                key,
                count,
                std::time::Instant::now(),
            );
        badge_pill(cx).child(motion::roll_in(
            badge_text(count),
            SharedString::from(format!("badge-{key}-{count}")),
            animate,
        ))
    }
}

fn time_label(timestamp_ms: i64) -> String {
    local_time(timestamp_ms)
        .map(|time| time.strftime("%H:%M").to_string())
        .unwrap_or_default()
}

fn day_label(timestamp_ms: i64) -> String {
    let Some(date) = day_of(timestamp_ms) else {
        return String::new();
    };
    let today = jiff::ZonedDateTime::now().date();
    if date == today {
        "Today".into()
    } else if today.yesterday().ok() == Some(date) {
        "Yesterday".into()
    } else {
        date.strftime("%A, %-d %B %Y").to_string()
    }
}

fn secret_store_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else if cfg!(target_os = "windows") {
        "Windows Credential Manager"
    } else {
        "system keyring"
    }
}

impl Render for MatrixApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.workspace_scale = if self.herdr { f32::from(window.rem_size()) / 16. } else { 1. };
        if self.native.is_some() {
            return self.native_conversation(window, cx).into_any_element();
        }
        self.fresh.narrow = self.herdr && window.viewport_size().width < px(700.);
        if !self.fresh.narrow {
            self.fresh.inbox = false;
        }
        if self.herdr {
            // The inherited pipe carries selection only. The Matrix device keeps the timeline.
            use std::io::Write;
            let room = self.snapshot.rooms.iter().find(|r| {
                self.navigation.selected_room.as_ref() == Some(&r.id)
                    && self.snapshot.selected_room == r.id && self.snapshot.timeline_ready
            });
            let active = self.snapshot.session_state == twayblade_core::auth::SessionState::Active;
            let route = room.filter(|_| active && !self.fresh.active && !self.fresh.narrow
                && !self.adding_account && self.management.is_none())
                .and_then(|r| {
                    let root = match &self.thread {
                        Some(t) if t.room == r.id && t.ready => Some(t.root.event_id.as_ref()?),
                        Some(_) => return None,
                        None => None,
                    };
                    let room = if self.preview { format!("!{}:preview.invalid", r.id) }
                        else { r.id.clone() };
                    Some(serde_json::json!({"owner": self.snapshot.user_id, "room": room,
                        "instance": self.snapshot.account_instance.to_string(),
                        "root": root, "encrypted": r.encrypted}))
                });
            // Keep the native viewer bound while a divider drag is in flight.
            let width = self.sidebar_drag.map(|(_, width)| width)
                .unwrap_or(self.preferences.appearance.conversation_list_width);
            let rail = if width == crate::preferences::Appearance::AVATAR_LIST { 0. } else { RAIL_WIDTH };
            let state = serde_json::json!({"version": 1, "route": route,
                "sidebar": ((rail + f32::from(width) + 6.) * theme::ui_scale()
                    * window.scale_factor()).round() as u32}).to_string();
            if let Some(host) = &mut self.host {
                let device = if self.preview { Some("PREVIEW") } else {
                    self.snapshot.security.devices.iter().find(|device| device.current && device.verified)
                        .map(|device| device.id.as_str())
                };
                self.herdr_view = host.select(route.as_ref(), device);
            } else if self.herdr_selection.as_ref() != Some(&state) {
                self.herdr_view = None;
                self.herdr_revision += 1;
                let _sent = writeln!(std::io::stdout().lock(), "herdr-selection {} {state}",
                    self.herdr_revision);
                self.herdr_selection = Some(state);
            }
        }
        self.notification_window_active = window.is_window_active();
        self.notification_config();
        if self.details_open
            && self.info_tab == crate::app::InfoTab::Files
            && self.backend.is_some()
            && !self.preview
            && !self.snapshot.selected_room.is_empty()
            && self.snapshot.media.room != self.snapshot.selected_room
            && self.gallery_requested != self.snapshot.selected_room
            && !self.snapshot.media.loading
        {
            self.gallery_requested = self.snapshot.selected_room.clone();
            let kind = self.snapshot.media.kind;
            self.load_media(kind, window, cx);
        }
        // Presence is observed only for what is on screen: DM partners in the
        // sidebar and, when the Members tab shows, the room's members (≤ 64).
        if self.snapshot.presence_enabled && self.backend.is_some() {
            let mut visible: Vec<String> = self
                .snapshot
                .rooms
                .iter()
                .filter_map(|room| room.partner.clone())
                .collect();
            if self.details_open && self.info_tab == crate::app::InfoTab::Members {
                visible.extend(
                    self.snapshot
                        .members
                        .iter()
                        .map(|member| member.user_id.clone()),
                );
            }
            visible.sort();
            visible.dedup();
            visible.truncate(64);
            if visible != self.presence_observed {
                self.presence_observed = visible.clone();
                self.observe_presence(visible);
            }
        }
        // A search result opened: scroll its message into view once.
        if let Some(event) = self.snapshot.focused_event.clone()
            && self.revealed_event.as_ref() != Some(&event)
            && let Some(ix) = self.groups.iter().position(|group| {
                self.snapshot.messages[group.clone()]
                    .iter()
                    .any(|message| message.event_id.as_ref() == Some(&event))
            })
        {
            self.revealed_event = Some(event);
            self.scroller
                .update(cx, |state, cx| state.scroll_to_item(ix, cx));
        }
        // "Message #General" names the destination, as Slack does.
        let placeholder: SharedString = self
            .snapshot
            .rooms
            .iter()
            .find(|room| self.navigation.selected_room.as_ref() == Some(&room.id))
            .map(|room| {
                if room.direct {
                    format!("Message {}", room.name)
                } else {
                    format!("Message #{}", room.name)
                }
            })
            .unwrap_or_else(|| "Message".into())
            .into();
        if self.composer_placeholder != placeholder {
            self.composer_placeholder = placeholder.clone();
            self.composer.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx)
            });
        }
        if let Some(viewer) = &mut self.viewer {
            viewer.clamp_pan(window);
        }
        self.sync_call_views(window, cx);
        self.sync_ringtone();
        self.sync_room_loading(cx);
        self.sync_message_cursors(window, cx);
        if self.security_open {
            self.security_open = false;
            self.open_settings(crate::ui::settings::Section::Security, cx);
        }
        let content = if self.snapshot.session_state != twayblade_core::auth::SessionState::Active {
            self.session_recovery_view(cx)
        } else if self.snapshot.user_id.is_empty() {
            self.sign_in_view(cx)
        } else if self.call_fills_window() {
            self.call_full_screen_view(cx)
        } else {
            let reduce = self.snapshot.reduce_motion;
            let panel = if self.management.is_some() || self.fresh.active || self.fresh.inbox {
                None
            } else if self.search_open {
                Some(("panel-search", self.search_view(cx)))
            } else if self.thread.is_some() {
                Some(("panel-thread", self.thread_view(cx)))
            } else if self.profile.is_some() {
                Some(("panel-profile", self.profile_view(cx)))
            } else if self.details_open && self.navigation.selected_room.is_some() {
                Some(("panel-details", self.details_view(cx)))
            } else {
                None
            }
            // The side panel slides in from the trailing edge when it opens or changes.
            .map(|(key, panel)| {
                motion::slide_in(
                    // The window-relative width cap lives here, on the panel's direct row child.
                    h_flex()
                        .id(SharedString::from(format!("{key}-region")))
                        .role(Role::Complementary)
                        .aria_label(match key {
                            "panel-search" => "Message search",
                            "panel-thread" => "Thread",
                            "panel-profile" => "Profile",
                            _ => "Room info",
                        })
                        .test_support()
                        .h_full()
                        .flex_none()
                        .max_w(relative(0.32))
                        .items_stretch()
                        .child(panel),
                    key,
                    reduce,
                )
            });
            let room_key = SharedString::from(format!(
                "conversation-{}",
                self.navigation.selected_room.as_deref().unwrap_or("none")
            ));
            let full_page = self
                .management
                .as_ref()
                .is_some_and(|page| !page.kind.is_dialog());
            let dialog = self
                .management
                .as_ref()
                .is_some_and(|page| page.kind.is_dialog());
            let sheet_focus = self
                .management
                .as_ref()
                .map_or_else(|| self.focus.clone(), |page| page.focus.clone());
            let workspace_list=self.host.as_ref().is_some_and(|h|h.workspace_sidebar);
            let show_room_list=self.sidebar_open || (self.herdr && !workspace_list);
            v_flex()
                .size_full()
                .when(!workspace_list, |view| view.child(if self.fresh.narrow {
                    h_flex().justify_between().p(px(6.)).child(Button::new("open-conversations").ghost()
                        .label(if self.fresh.inbox { "Back" } else { "Chats" })
                        .on_click(cx.listener(|this,_,_,cx| { this.fresh.inbox = !this.fresh.inbox; cx.notify(); })))
                        .child(Button::new("narrow-new-chat").ghost().label("New chat")
                            .on_click(cx.listener(|this,_,w,cx| this.open_fresh(w,cx)))).into_any_element()
                } else { self.window_titlebar(cx) }))
                .child(
                    h_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .items_stretch()
                        .when(!self.fresh.narrow && !self.avatar_list() && (!workspace_list || show_room_list), |row| row.child(self.rail_view(cx)))
                        .when(if self.fresh.narrow { self.fresh.inbox } else { show_room_list },
                            |row| row.child(self.sidebar_view(cx)))
                        .when(self.herdr && !self.fresh.narrow && show_room_list, |row| row.child(self.resize_list(cx)))
                        .when(!self.fresh.narrow || !self.fresh.inbox, |row| row.child(if full_page {
                            self.management_view(cx)
                        } else if self.fresh.active {
                            self.fresh_view(cx)
                        } else if let Some((_,chat)) = self.host.as_ref().and_then(|h|h.selected_workspace.as_ref()) {
                            div().flex_1().min_w_0().h_full().child(chat.clone()).into_any_element()
                        } else if let Some(pane) = self.host.as_ref().and_then(|host| host.pane.as_ref()) {
                            div().flex_1().min_w_0().h_full().child(pane.clone()).into_any_element()
                        } else {
                            // Switching rooms crossfades the conversation briefly.
                            motion::fade_in(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .items_stretch()
                                    .child(self.conversation_view(cx)),
                                room_key,
                                reduce,
                            )
                        }))
                        .children(panel)
                        .children(self.incoming_call_card(cx))
                        // Create Room / New DM / Join Space: a small sheet over a dimmed window.
                        .when(dialog, |row| {
                            row.child(
                                div()
                                    .id("management-backdrop")
                                    .absolute()
                                    .inset_0()
                                    .occlude()
                                    .bg(gpui_kit::black().opacity(0.35))
                                    .flex()
                                    .items_start()
                                    .justify_center()
                                    .pt(px(72.))
                                    .capture_any_mouse_down(cx.listener(
                                        |this, event: &MouseDownEvent, window, cx| {
                                            if let MouseButton::Navigate(direction) = event.button {
                                                if direction == NavigationDirection::Back {
                                                    this.close_management_page(window, cx);
                                                }
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_management_page(window, cx);
                                    }))
                                    .child(motion::rise(
                                        div().child(
                                            div()
                                                .id("management-sheet")
                                                .role(Role::Dialog)
                                                .aria_label(
                                                    self.management
                                                        .as_ref()
                                                        .map_or("Dialog", |page| {
                                                            Self::management_title(&page.kind)
                                                        }),
                                                )
                                                .w(px(440.))
                                                .rounded(px(12.))
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(cx.theme().border)
                                                .shadow_lg()
                                                // Clicks inside the sheet must not close it.
                                                .on_click(|_, _, cx| cx.stop_propagation())
                                                .child(self.management_view(cx))
                                                // Tab cycles inside the sheet; the trap also tracks its focus.
                                                .focus_trap("management-dialog", &sheet_focus)
                                                .test_support(),
                                        ),
                                        "management-dialog-motion",
                                        reduce,
                                    )),
                            )
                        }),
                )
                .into_any_element()
        };
        // The sidebar applied the Archive scroll while building `content`.
        self.reveal_archive = false;
        let overlay = if self.avatar_viewer.is_some() {
            Some(self.avatar_viewer_view(window, cx))
        } else {
            self.viewer.as_ref().map(|_| self.viewer_view(window, cx))
        };
        let workspace = !self.security_open
            && !self.snapshot.user_id.is_empty()
            && self.snapshot.session_state == twayblade_core::auth::SessionState::Active;
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("Twayblade")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some((start, width)) = this.sidebar_drag {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.finish_list_drag(window, cx);
                        return;
                    }
                    let delta = (f32::from(event.position.x) - start) / theme::ui_scale();
                    let next = crate::preferences::Appearance::dragged_list_width(f32::from(width) + delta);
                    if this.preferences.appearance.conversation_list_width != next {
                        this.preferences.appearance.conversation_list_width = next;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, window, cx| this.finish_list_drag(window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, window, cx| this.finish_list_drag(window, cx)))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if let MouseButton::Navigate(direction) = event.button {
                    this.navigate_history(direction == NavigationDirection::Back, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if workspace && this.herdr && !this.host.as_ref().is_some_and(|h| h.workspace_sidebar)
                    && this.viewer.is_none() && this.avatar_viewer.is_none()
                    && this.management.is_none() && !this.adding_account && !this.search_open
                    && !mods.alt && !mods.shift && !mods.function
                    && (mods.control && !mods.platform || cfg!(target_os = "macos") && mods.platform && !mods.control) {
                    if event.keystroke.key == "n" && !this.fresh.bot.is_empty() {
                        this.open_fresh(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if let Ok(number @ 1..=9) = event.keystroke.key.parse::<usize>()
                        && let Some(room) = this.numbered_room(number) {
                        this.select_room(room, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if this.viewer.is_none()
                    && !this.spotlight_key(event, window, cx)
                    && !this.mention_key(&event.keystroke.key, window, cx)
                {
                    this.emoji_key(&event.keystroke.key, window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &crate::app::IncreaseScale, window, cx| {
                    if this.herdr { this.message_size_step(1, window, cx) } else { this.change_scale(5, window, cx) }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app::DecreaseScale, window, cx| {
                    if this.herdr { this.message_size_step(-1, window, cx) } else { this.change_scale(-5, window, cx) }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::app::ResetScale, window, cx| {
                if this.herdr {
                    this.preferences.appearance.message_size = crate::preferences::Appearance::default().message_size;
                    this.appearance_changed(window, cx);
                } else { this.reset_scale(window, cx) }
            }))
            .on_action(cx.listener(|this, _: &crate::app::OpenSettings, _, cx| {
                this.open_settings(crate::ui::settings::Section::Appearance, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::ShowKeyboardShortcuts, _, cx| {
                    this.open_settings(crate::ui::settings::Section::Keyboard, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::FocusNextArea, window, cx| {
                    this.focus_next_area(true, window, cx)
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::shortcuts::FocusPreviousArea, window, cx| {
                    this.focus_next_area(false, window, cx)
                },
            ))
            .on_action(cx.listener(|this, _: &FindConversation, window, cx| {
                this.search.update(cx, |state, cx| state.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &crate::app::ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &crate::app::NavigateBack, window, cx| {
                    this.navigate_history(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app::NavigateForward, window, cx| {
                    this.navigate_history(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &CloseProfile, window, cx| {
                if this.notifications_open {
                    this.close_notifications(window, cx);
                } else if this.adding_account {
                    this.cancel_add_account(window, cx);
                } else if this.call_fills_window() {
                    this.toggle_call_full_screen(window, cx);
                } else if this.call_focus.is_some() && this.live_call().is_some() {
                    this.call_focus = None;
                    cx.notify();
                } else if this.viewer.is_some() {
                    this.close_viewer(window, cx);
                } else if this.emoji_picker.is_some() {
                    this.close_emoji(window, cx);
                } else if this.edit_session.is_some() {
                    this.end_edit(window, cx);
                } else if this
                    .management
                    .as_ref()
                    .is_some_and(|page| page.kind.is_dialog())
                {
                    this.close_management_page(window, cx);
                } else {
                    this.dismiss_panel(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &ToggleDetails, window, cx| this.toggle_details(window, cx)),
            )
            .on_action(cx.listener(
                |this, _: &crate::shortcuts::ToggleCallFullScreen, window, cx| {
                    this.toggle_call_full_screen(window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::ToggleMute, _, cx| {
                    this.call_shortcut(calls::CallShortcut::Mute, None, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::ToggleCamera, _, cx| {
                    this.call_shortcut(calls::CallShortcut::Camera, None, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::ToggleScreenShare, _, cx| {
                    this.call_shortcut(calls::CallShortcut::Screen, None, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::shortcuts::LeaveCall, _, cx| {
                this.call_shortcut(calls::CallShortcut::Leave, None, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::AnswerCall, window, cx| {
                    this.call_shortcut(calls::CallShortcut::Answer, Some(window), cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::shortcuts::DeclineCall, _, cx| {
                    this.call_shortcut(calls::CallShortcut::Decline, None, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NewRoom, window, cx| {
                if !this.snapshot.user_id.is_empty() {
                    this.open_management(crate::ui::spaces::ManageKind::Create, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::app::NewBotQuestion, window, cx| {
                if this.herdr && !this.fresh.bot.is_empty() && !this.snapshot.user_id.is_empty()
                    && !this.security_open && !this.adding_account {
                    this.open_fresh(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewDirectMessage, window, cx| {
                if !this.snapshot.user_id.is_empty() {
                    this.open_management(crate::ui::spaces::ManageKind::Dm, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &JoinSpace, window, cx| {
                if !this.snapshot.user_id.is_empty() {
                    this.open_management(crate::ui::spaces::ManageKind::JoinSpace, window, cx);
                }
            }))
            // Full-screen flows (sign-in, settings, recovery) still need a title-bar
            // row on macOS: it clears the traffic lights and moves the window.
            .when(!workspace && cfg!(target_os = "macos"), |view| {
                view.child(self.toolbar("window-toolbar", cx).h(px(32.)))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .when(self.adding_account && workspace, |view| {
                        view.child(self.add_account_sheet(cx))
                    })
                    .children(overlay)
                    .when(workspace, |view| view.children(self.update_card(cx)))
                    .children(self.spotlight_view(window, cx))
                    .when(self.notification_sample, |view| {
                        view.child(self.notification_sample_view(cx))
                    }),
            )
            .into_any_element()
    }
}

/// A brief confirmation in the window's toast stack that hides on its own,
/// for results with nothing else on screen to show them: copied, saved, sent.
pub(crate) fn toast(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt as _;
    window.push_notification(
        gpui_kit::component::notification::Notification::success(text).autohide(true),
        cx,
    );
}

pub(crate) fn copy_button(id: impl Into<ElementId>, label: &'static str, text: SharedString) -> Button {
    Button::new(id).ghost().size(px(24.)).icon(IconName::Copy)
        .accessibility_label(label).tooltip(label)
        .on_click(move |_, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            toast("Copied", window, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::count_changed;
    use std::{collections::HashMap, time::Duration, time::Instant};

    #[test]
    fn badge_counts_roll_only_when_a_shown_count_changes() {
        let mut seen = HashMap::new();
        let start = Instant::now();
        // First sight, as at launch: no roll.
        assert!(!count_changed(&mut seen, "room", 3, start));
        assert!(!count_changed(&mut seen, "room", 3, start));
        // A new message: the new count rolls in, then settles.
        assert!(count_changed(&mut seen, "room", 4, start));
        assert!(count_changed(
            &mut seen,
            "room",
            4,
            start + Duration::from_millis(100)
        ));
        assert!(!count_changed(
            &mut seen,
            "room",
            4,
            start + Duration::from_secs(1)
        ));
    }
}
