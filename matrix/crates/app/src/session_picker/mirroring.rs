// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use serde_json::{Value, json};

impl NativeSession {
    /// This is the only write to the host's mirror settings. Account verification,
    /// device policy, journal positions and the Matrix credentials stay on that host.
    pub fn share_matrix(&self, owner: &str) -> Result<(Option<String>, String), String> {
        if !self.valid()
            || !matches!(self.provider.as_str(), "claude" | "codex")
            || owner.is_empty()
        {
            return Err("Select a Codex or Claude conversation first.".into());
        }
        let request = json!({
            "owner": owner, "provider": self.provider, "id": self.id, "native_id": self.native_id
        });
        let reply = self
            .call(&["mirror-session"], Some(&request))
            .map_err(|_| "Check the host connection and its Matrix mirror helper.".to_owned())?;
        result(&reply, owner, &self.id)
    }
}

fn result(reply: &Value, owner: &str, id: &str) -> Result<(Option<String>, String), String> {
    if reply["owner"] != owner || reply["id"] != id || !reply["root"].is_null() {
        return Err("The host couldn’t confirm this Matrix account and session.".into());
    }
    if reply["status"] == "pending" {
        return Ok((
            None,
            "Waiting for the host. Check Matrix invitations shortly.".into(),
        ));
    }
    let room = bound_room(reply, id, owner)
        .filter(|r| !r.chars().any(|c| c.is_whitespace() || c.is_control()))
        .ok_or("The host couldn’t open this mirror. Check the session and the relay.")?;
    let status = match reply["replies"].as_str() {
        Some("active") => "Approved devices can reply to this session.",
        Some("pending") => "Checking approved devices. Wait for replies to turn on.",
        Some("paused") => "Replies paused. Check device verification and room membership.",
        Some("invite") => "Accept the Matrix invitation. Wait for replies to turn on.",
        Some("no_writer") => "Read only. Use the existing terminal for input.",
        Some("no_devices") => "Read only. No devices approved on this host.",
        _ => "Room linked. Replies aren’t confirmed.",
    };
    Ok((Some(room), status.to_owned()))
}

impl SessionPicker {
    pub(super) fn share_session(&mut self, session: NativeSession, cx: &mut Context<Self>) {
        self.details = None;
        let Some(account) = crate::matrix_account(&self.rooms, cx) else {
            self.error = Some("Sign in to Matrix to share this conversation.".into());
            cx.notify();
            return;
        };
        self.error = Some("Checking Matrix room…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let who = account.0.clone();
            let key = session.chat_key();
            let result = cx
                .background_spawn(async move {
                    let (room, message) = session.share_matrix(&who)?;
                    if let Some(room) = room.as_ref()
                        && let Some(path) = saved_chats::path()
                    {
                        saved_chats::link(
                            &path,
                            &session,
                            &SharedRoom {
                                owner: who,
                                room: room.clone(),
                            },
                        )
                        .map_err(|_| "Room linked. Couldn’t save the local shortcut.".to_owned())?;
                    }
                    Ok::<_, String>((room, message))
                })
                .await;
            let _ = this.update(cx, |p, cx| {
                if crate::matrix_account(&p.rooms, cx) != Some(account.clone()) {
                    return;
                }
                let selected = p.selected_session(cx).is_some_and(|s| s.chat_key() == key);
                let message = match result {
                    Ok((room, message)) => {
                        if let Some(saved) = p
                            .opened
                            .iter_mut()
                            .find(|r| r.session(&p.helper).is_some_and(|s| s.chat_key() == key))
                        {
                            saved.follow_mirror = true;
                            if let Some(room) = room {
                                saved.shared = Some(SharedRoom {
                                    owner: account.0,
                                    room,
                                });
                            }
                            p.checked.clear();
                            p.install(cx);
                        }
                        message
                    }
                    Err(error) => error,
                };
                if selected {
                    p.error = Some(message);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Value, json, result};
    #[test]
    fn only_a_confirmed_room_and_grant_advertise_replies() {
        let mut response = json!({"status":"bound","owner":"@me:test","id":"abc","room":"!x:test","replies":"active"});
        let check = |r: &Value| result(r, "@me:test", "abc");
        assert!(check(&response).unwrap().1.contains("can reply"));
        assert!(result(&response, "@other:test", "abc").is_err());
        assert!(result(&response, "@me:test", "xyz").is_err());
        for mode in ["pending", "invite", "no_writer", "paused", "unknown"] {
            response["replies"] = json!(mode);
            assert!(!check(&response).unwrap().1.contains("can reply"));
        }
        response["root"] = json!("$thread");
        assert!(check(&response).is_err());
        response["root"] = Value::Null;
        response["room"] = json!("!a b");
        assert!(check(&response).is_err());
        response["status"] = json!("pending");
        assert!(check(&response).unwrap().0.is_none());
    }
}
