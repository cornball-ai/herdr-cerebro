// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Live text is ephemeral. Never put it in the global call bar or room caches.
#[cfg(feature = "calls")]
use matrix_sdk::{
    Room,
    deserialized_responses::{AlgorithmInfo, EncryptionInfo},
    event_handler::EventHandlerDropGuard,
    ruma::{events::AnyToDeviceEvent, serde::Raw},
};
use serde_json::Value;
#[cfg(feature = "calls")]
use std::sync::{Arc, Mutex};
#[cfg(feature = "calls")]
use twayblade_core::calls::native::{Member, members};

#[cfg(feature = "calls")]
pub(super) struct Captions {
    latest: Arc<Mutex<(u64, Value)>>,
    _guard: EventHandlerDropGuard,
}

fn turns(value: &Value, live: bool) -> Option<Value> {
    let rows = value.as_array()?;
    if rows.is_empty() || rows.len() > if live { 12 } else { 128 } {
        return None;
    }
    let mut left = if live { 12_000usize } else { 24_000 };
    let mut clean = Vec::with_capacity(rows.len());
    for row in rows {
        let side = row["side"].as_str()?;
        let text = row["text"].as_str()?;
        let settled = row["final"].as_bool()?;
        left = left.checked_sub(text.len())?;
        if !matches!(side, "caller" | "reply") || text.trim().is_empty() || (!live && !settled) {
            return None;
        }
        clean.push(serde_json::json!({"side":side,"text":text,"final":settled}));
    }
    Some(Value::Array(clean))
}

// The sender is still the bot. A transcript is its account of a conversation.
pub(crate) fn saved(content: &Value, sender: &str, peer: &str, owner: &str) -> Option<Value> {
    let tag = &content["ai.cornball.voice"];
    if peer.is_empty()
        || sender != peer
        || sender == owner
        || tag["caller"] != owner
        || tag["v"] != 2
        || tag["side"] != "call"
        || tag["final"] != true
        || content["msgtype"] != "m.text"
    {
        return None;
    }
    turns(&tag["turns"], false)
}

#[cfg(feature = "calls")]
fn matches_call(
    body: &Value,
    room: &str,
    own: &str,
    local: &str,
    peer: &str,
    remote: &str,
    current: &[Member],
) -> bool {
    body["room_id"] == room
        && current
            .iter()
            .all(|m| m.user_id == own || m.user_id == peer)
        && current.iter().any(|m| {
            m.user_id == own
                && m.device_id == local
                && body["caller_started"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    == Some(m.created_ms)
        })
        && current
            .iter()
            .any(|m| m.user_id == peer && m.device_id == remote)
}

#[cfg(feature = "calls")]
impl Captions {
    pub(super) fn listen(room: &Room, peer: &str) -> Option<Self> {
        if peer.is_empty() || peer == room.own_user_id().as_str() {
            return None;
        }
        let local = room.client().device_id()?.to_string();
        let latest = Arc::new(Mutex::new((0, Value::Null)));
        let handle = room.client().add_event_handler({
            let room = room.clone();
            let peer = peer.to_owned();
            let latest = latest.clone();
            move |raw: Raw<AnyToDeviceEvent>, info: Option<EncryptionInfo>| {
                let (room, peer, local, latest) =
                    (room.clone(), peer.clone(), local.clone(), latest.clone());
                async move {
                    let Some(info) = info else { return };
                    if raw.json().get().len() > 32000
                        || info.sender != peer.as_str()
                        || info.forwarder.is_some()
                        || !matches!(
                            info.algorithm_info,
                            AlgorithmInfo::OlmV1Curve25519AesSha2 { .. }
                        )
                        || raw.get_field::<String>("type").ok().flatten().as_deref()
                            != Some("ai.cornball.voice.caption")
                        || raw.get_field::<String>("sender").ok().flatten().as_ref() != Some(&peer)
                    {
                        return;
                    }
                    let Some(device) = info.sender_device else {
                        return;
                    };
                    let Ok(Some(body)) = raw.get_field::<Value>("content") else {
                        return;
                    };
                    let Some(seq) = body["seq"].as_u64() else {
                        return;
                    };
                    let Some(rows) = turns(&body["turns"], true) else {
                        return;
                    };
                    let Ok(current) = members(&room).await else {
                        return;
                    };
                    if matches_call(
                        &body,
                        room.room_id().as_str(),
                        room.own_user_id().as_str(),
                        &local,
                        &peer,
                        device.as_str(),
                        &current,
                    ) && let Ok(mut last) = latest.lock()
                        && seq > last.0
                    {
                        *last = (seq, rows);
                    }
                }
            }
        });
        Some(Self {
            latest,
            _guard: room.client().event_handler_drop_guard(handle),
        })
    }

    pub(super) fn rows(&self) -> Option<(u64, Value)> {
        Some(self.latest.lock().ok()?.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(feature = "calls")]
    #[test]
    fn only_the_current_desktop_and_peer_can_supply_live_captions()
    -> Result<(), Box<dyn std::error::Error>> {
        let desktop = Member {
            user_id: "@me:example.org".parse()?,
            device_id: "DESK".into(),
            member_id: String::new(),
            created_ms: 144,
            expires_ms: None,
            service_url: None,
            alias: None,
        };
        let bot = Member {
            user_id: "@bot:example.org".parse()?,
            device_id: "BOT".into(),
            ..desktop.clone()
        };
        let check = |ts: u64, remote, users: &[Member]| {
            matches_call(
                &json!({"room_id":"r","caller_started":ts.to_string()}),
                "r",
                "@me:example.org",
                "DESK",
                "@bot:example.org",
                remote,
                users,
            )
        };
        let mut users = vec![desktop, bot];
        assert!(check(144, "BOT", &users));
        assert!(!check(143, "BOT", &users));
        assert!(!check(144, "OTHER", &users));
        users[0].device_id = "PHONE".into();
        assert!(!check(144, "BOT", &users));
        Ok(())
    }

    #[test]
    fn only_settled_bounded_transcripts_from_the_dm_peer_are_cards() {
        let row = json!({"text":"hello","side":"caller","final":true});
        let mut body = json!({"msgtype":"m.text","ai.cornball.voice":{"v":2,"caller":"a","side":"call","final":true,"turns":[row]}});
        assert!(saved(&body, "b", "b", "a").is_some());
        assert!(saved(&body, "c", "b", "a").is_none());
        assert!(saved(&body, "b", "b", "c").is_none());
        body["ai.cornball.voice"]["turns"][0]["final"] = json!(false);
        assert!(saved(&body, "b", "b", "a").is_none());
        assert!(turns(&json!(vec![row; 13]), true).is_none());
    }
}
