// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared ACP v1 session/update input for a chat attached to a terminal.
//! This observer has no agent RPC client. Compose belongs to the terminal.
use super::{MatrixApp, messages, model};
use agent_chat::{Notification, Transcript};
use gpui_kit::{AnyView, App};
use std::rc::Rc;

pub type Compose = Rc<dyn Fn(&str, &mut App) -> Result<(), String>>;

pub(crate) struct Attached {
    pub(super) transcript: Transcript,
    pub(super) compose: Compose,
}

pub fn attached_session(view: &AnyView, cx: &App) -> Option<String> {
    let chat = view.clone().downcast::<MatrixApp>().ok()?;
    let native = chat.read(cx).native.as_ref()?;
    if !native.read_error.is_empty() { return None; }
    native.attached.as_ref()?.transcript.session_id().map(str::to_owned)
}

pub fn terminal_events(view: &AnyView, events: &[Notification], ended: bool, cx: &mut App) {
    let Ok(chat) = view.clone().downcast::<MatrixApp>() else {
        return;
    };
    chat.update(cx, |this, cx| {
        let Some(native) = this.native.as_mut() else { return };
        let Some(attached) = &mut native.attached else { return };
        let transcript = &mut attached.transcript;
        let mut changed = false;
        let mut invalid = false;
        for event in events {
            match transcript.accept(event) {
                Ok(update) => changed |= update,
                Err(_) => { invalid = true; break; }
            }
        }
        if invalid || ended {
            native.read_error = "The session changed or the transcript disconnected. Return to Terminal and open Chat again.".into();
        }
        native.writable = transcript.ready() && native.read_error.is_empty();
        if changed && transcript.ready() {
            let follow = this.snapshot.messages.is_empty()
                || native.scroll.offset().y <= -native.scroll.max_offset().y + gpui_kit::px(3.);
            this.snapshot.messages = messages(transcript.rows(), &native.session.provider);
            this.groups = model::grouped(&this.snapshot.messages);
            if follow { native.scroll.scroll_to_bottom(); }
        }
        if changed || invalid || ended { cx.notify(); }
    });
}
