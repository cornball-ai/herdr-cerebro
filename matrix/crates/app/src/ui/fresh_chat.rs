use super::*;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use std::collections::HashMap;

pub(crate) struct FreshChat {
    pub(crate) bot: String,
    pub(crate) active: bool,
    pub(crate) narrow: bool,
    pub(crate) inbox: bool,
    pub(crate) input: Entity<TextareaState>,
    pending_room: Option<String>,
    busy: bool,
    error: Option<String>,
    pub(crate) preview_messages: HashMap<String, (String, i64)>,
}

impl FreshChat {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<MatrixApp>) -> (Self, Subscription) {
        let bot = std::env::var("TWAYBLADE_START_BOT").unwrap_or_default();
        let active = !bot.is_empty() && std::env::var("TWAYBLADE_HERDR").as_deref() == Ok("1");
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message")
                .auto_grow(1, 5)
                .submit_on_enter(true)
        });
        let listener =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    this.submit_fresh(window, cx);
                }
                cx.notify();
            });
        (
            Self {
                bot,
                active,
                narrow: false,
                inbox: false,
                input,
                pending_room: None,
                busy: false,
                error: None,
                preview_messages: HashMap::new(),
            },
            listener,
        )
    }
    fn name(&self) -> String {
        let local = self
            .bot
            .trim_start_matches('@')
            .split(':')
            .next()
            .unwrap_or_default();
        let mut chars = local.chars();
        chars
            .next()
            .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
            .unwrap_or_default()
    }
}

impl MatrixApp {
    pub(crate) fn reset_fresh_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fresh.active = self.herdr && !self.fresh.bot.is_empty();
        self.fresh.inbox = false;
        self.fresh.busy = false;
        self.fresh.pending_room = None;
        self.fresh.error = None;
        self.fresh
            .input
            .update(cx, |v, cx| v.set_value("", window, cx));
    }
    pub(crate) fn open_fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h)=&mut self.host {h.selected_workspace=None;}
        self.fresh.active = true;
        self.fresh.inbox = false;
        self.management = None;
        self.save_room_position(cx);
        self.search_open = false;
        self.profile = None;
        self.details_open = false;
        self.navigation.selected_room = None;
        self.restore_room = None;
        self.queue_selection(None, window, cx);
        self.fresh.input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    pub(crate) fn fresh_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.fresh.name();
        let can_send = !self.fresh.busy && !self.fresh.input.read(cx).value().trim().is_empty();
        v_flex()
            .id("fresh-chat")
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_center()
            .items_center()
            .p(px(if self.fresh.narrow { 16. } else { 32. }))
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .key_context("Composer")
                    .w_full()
                    .max_w(px(520.))
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("New chat with {name}")),
                    )
                    .child(
                        Textarea::new(&self.fresh.input)
                            .disabled(self.fresh.busy || self.fresh.pending_room.is_some()),
                    )
                    .when_some(self.fresh.error.as_ref(), |v, e| {
                        v.child(
                            h_flex()
                                .id("fresh-send-status")
                                .role(Role::Status)
                                .text_color(cx.theme().muted_foreground)
                                .gap(px(6.)).child(div().flex_1().child(e.clone()))
                                .child(copy_button("fresh-copy-error", "Copy error", e.clone().into())),
                        )
                    })
                    .child(
                        h_flex().justify_end().child(
                            Button::new("send-first-prompt")
                                .primary()
                                .disabled(!can_send)
                                .label(if self.fresh.busy {
                                    "Starting…"
                                } else if self.fresh.pending_room.is_some() {
                                    "Retry send"
                                } else {
                                    "Send"
                                })
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.submit_fresh(window, cx)
                                    }),
                                ),
                        ),
                    ),
            )
            .into_any_element()
    }
    fn submit_fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.fresh.input.read(cx).value().trim().to_owned();
        if !self.fresh.active
            || self.fresh.inbox
            || self.fresh.busy
            || text.is_empty()
            || self.snapshot.user_id.is_empty()
            || self.snapshot.session_state != twayblade_core::auth::SessionState::Active
        {
            return;
        }
        let name = self.fresh.name();
        if self.preview {
            let id = format!("offline-topic-{}", self.fresh.preview_messages.len() + 1);
            let now = jiff::Timestamp::now().as_millisecond();
            self.fresh
                .preview_messages
                .insert(id.clone(), (text.clone(), now));
            self.snapshot.rooms.insert(
                0,
                crate::backend::Room {
                    id: id.clone(),
                    name,
                    encrypted: true,
                    recency: now as u64,
                    ..Default::default()
                },
            );
            self.snapshot.activity_previews.insert(
                id.clone(),
                twayblade_core::activity::RoomPreview {
                    room: id.clone(),
                    sender: self.snapshot.user_id.clone(),
                    sender_name: "You".into(),
                    own: true,
                    body: twayblade_core::activity::PreviewBody::Text(text),
                    timestamp_ms: now as u64,
                },
            );
            self.finish_fresh(id, window, cx);
            return;
        }
        if self.backend.is_none() {
            return;
        }
        self.fresh.busy = true;
        self.fresh.error = None;
        let owner = self.snapshot.account_instance;
        let bot = self.fresh.bot.clone();
        if let Some(room) = self.fresh.pending_room.clone() {
            self.send_fresh_in(owner, room, text, window, cx);
        } else {
            self.job(
                window,
                cx,
                move |b| b.open_agent_topic(owner, &bot, &name),
                move |this, result, window, cx| {
                    if this.snapshot.account_instance != owner {
                        return;
                    }
                    match result {
                        Ok(room) => {
                            this.fresh.pending_room = Some(room.clone());
                            this.send_fresh_in(owner, room, text, window, cx);
                        }
                        Err(e) => {
                            this.fresh.busy = false;
                            this.fresh.error = Some(e.to_string());
                        }
                    }
                },
            );
        }
        cx.notify();
    }
    fn send_fresh_in(
        &mut self,
        owner: u128,
        room: String,
        text: String,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let bot = self.fresh.bot.clone();
        let dest = room.clone();
        self.job(
            window,
            cx,
            move |b| b.post_agent_opening(owner, &dest, &bot, &text),
            move |this, result, window, cx| {
                if this.snapshot.account_instance != owner {
                    return;
                }
                this.fresh.busy = false;
                match result {
                    Ok(()) => this.finish_fresh(room, window, cx),
                    Err(e) => this.fresh.error = Some(e.to_string()),
                }
            },
        );
    }
    fn finish_fresh(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.fresh.pending_room = None;
        self.fresh.error = None;
        self.fresh
            .input
            .update(cx, |v, cx| v.set_value("", window, cx));
        if self.fresh.active && !self.fresh.inbox {
            self.select_room(id, window, cx);
        }
    }
    pub(crate) fn load_fresh_preview(&mut self, id: &str) {
        if let Some((text, at)) = self.fresh.preview_messages.get(id) {
            self.snapshot.members = vec![
                crate::backend::Member {
                    user_id: self.snapshot.user_id.clone(),
                    display_name: "You".into(),
                    ..Default::default()
                },
                crate::backend::Member {
                    user_id: self.fresh.bot.clone(),
                    display_name: self.fresh.name(),
                    ..Default::default()
                },
            ];
            self.snapshot.messages = vec![crate::backend::Message {
                id: format!("opening-{id}"),
                sender: self.snapshot.user_id.clone(),
                display_name: "You".into(),
                body: text.clone(),
                rich: twayblade_core::rich_text::incoming_markdown(text).map(std::sync::Arc::new),
                timestamp_ms: *at,
                kind: crate::backend::MessageKind::Text,
                delivery: crate::backend::DeliveryState::Sent,
                ..Default::default()
            }];
        }
    }
}
