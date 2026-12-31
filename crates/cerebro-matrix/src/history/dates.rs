// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Display dates have a longer lifetime than unread counts. Keep just the
//! observed message time in the same private account slot as those counts.
use super::{Activity, Feed, RECENT_JOIN_MS};
use crate::save;
use matrix_sdk::{
    Client, Room, RoomState, deserialized_responses::TimelineEvent,
    latest_events::LatestEventValue, room::MessagesOptions, ruma::RoomId,
};
use serde_json::Value;
use std::time::Duration;
use tokio::task::JoinSet;
use twayblade_core::calls::ringing::now_ms;

pub(super) fn is_message(event: &Value) -> bool {
    event["unsigned"]["redacted_because"].is_null()
        && matches!(
            event["type"].as_str(),
            Some("m.room.message" | "m.room.encrypted")
        )
        && event["content"]["m.relates_to"]["rel_type"] != "m.replace"
}

impl Activity {
    // A resumed sync can omit rooms left while this reader was offline.
    // Apply membership to both files, including dates seeded from old badges.
    pub(super) fn retain_joined(&mut self, client: &Client) {
        let now = now_ms();
        let joined = |id: &str| {
            RoomId::parse(id)
                .ok()
                .and_then(|id| client.get_room(&id))
                .is_some_and(|room| room.state() == RoomState::Joined && !room.is_space())
        };
        self.unread.retain(|id, row| {
            (row.count > 0 || now.saturating_sub(row.latest) < RECENT_JOIN_MS) && joined(id)
        });
        let before = self.latest.len();
        self.latest
            .retain(|id, at| *at > 0 && *at <= now && joined(id));
        self.dates_dirty |= before != self.latest.len();
    }

    pub(super) fn note(&mut self, room: &str, stamp: u64) {
        let stamp = stamp.min(now_ms());
        if stamp > self.latest.get(room).copied().unwrap_or(0) {
            self.latest.insert(room.to_owned(), stamp);
            self.dates_dirty = true;
        }
    }

    pub(super) fn save_dates(&mut self) {
        if self.dates_dirty
            && let Some(path) = &self.counts
        {
            if save(&path.with_extension("dates.json"), &self.latest).is_ok() {
                self.dates_dirty = false;
            } else {
                eprintln!("Unable to save local Matrix conversation dates.");
            }
        }
    }
}

// An invite or an unsent local echo also has an SDK timestamp. Neither
// should displace the last observed message or prevent history recovery.
fn summary(room: &Room) -> Option<u64> {
    match room.latest_event() {
        LatestEventValue::Remote(event) => {
            message_time(&event, room.encryption_state().is_encrypted())
        }
        _ => None,
    }
}

// A saved date can be older than the SDK's latest message, especially
// in the picker where the room may not yet have a Space. Only clone the
// SDK event to check its type if it can actually advance this date.
pub(super) fn latest(room: &Room, observed: Option<&u64>) -> u64 {
    let saved = observed.copied().unwrap_or_default();
    if room
        .latest_event_timestamp()
        .is_some_and(|t| u64::from(t.0) > saved)
        && let Some(at) = summary(room)
    {
        return saved.max(at.min(now_ms()));
    }
    saved
}

fn message_time(event: &TimelineEvent, encrypted: bool) -> Option<u64> {
    let raw = serde_json::from_str::<Value>(event.raw().json().get()).ok()?;
    if !is_message(&raw)
        || (encrypted && raw["type"] == "m.room.message" && event.encryption_info().is_none())
    {
        return None;
    }
    raw["origin_server_ts"].as_u64().filter(|t| *t > 0)
}

// Older workers only kept dates in memory. Read the local timeline first.
// If it has no messages, fetch bounded history without opening a tab or
// passing events through the unread and receipt handlers.
async fn previous_date(room: &Room) -> Option<u64> {
    let encrypted = room.encryption_state().is_encrypted();
    if let Some(events) = room.client().event_cache()
        && let Ok((cache, _lease)) = events.room(room.room_id()).await
        && let Ok(events) = cache.events().await
        && let Some(at) = events
            .iter()
            .filter_map(|ev| message_time(ev, encrypted))
            .max()
    {
        return Some(at);
    }
    let mut from = None;
    for _ in 0..4 {
        let mut options = MessagesOptions::backward();
        options.from = from.clone();
        options.limit = 32u32.into();
        options.filter.types = Some(vec!["m.room.message".into(), "m.room.encrypted".into()]);
        let page = room.messages(options).await.ok()?;
        if let Some(at) = page
            .chunk
            .iter()
            .filter_map(|ev| message_time(ev, encrypted))
            .max()
        {
            return Some(at);
        }
        if page.end.is_none() || page.end == from {
            break;
        }
        from = page.end;
    }
    None
}

async fn recover(room: Room, feed: Feed) {
    if room.state() != RoomState::Joined || room.is_space() {
        return;
    }
    let id = room.room_id().as_str();
    let at = if let Some(at) = summary(&room) {
        at
    } else {
        if feed.lock().is_ok_and(|f| f.latest.contains_key(id)) {
            return;
        }
        let Ok(Some(at)) = tokio::time::timeout(Duration::from_secs(8), previous_date(&room)).await
        else {
            return;
        };
        at
    };
    // A leave or a newer sync can race either source of dates.
    if let Ok(mut f) = feed.lock()
        && room.state() == RoomState::Joined
        && !room.is_space()
    {
        f.note(id, at);
    }
}

pub(super) async fn restore_bound_rooms(rooms: Vec<Room>, feed: Feed) {
    // Limit pressure on the homeserver without letting one slow bridge hold
    // up all the others. Keep results visible as they arrive and batch writes.
    let mut pending = JoinSet::new();
    for room in rooms {
        if pending.len() >= 4 {
            pending.join_next().await;
        }
        pending.spawn(recover(room, feed.clone()));
    }
    while pending.join_next().await.is_some() {}
    if let Ok(mut f) = feed.lock() {
        f.save_dates();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Result, ensure, read_json};
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn recovered_message_dates_respect_encryption_edits_and_redactions()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut raw = json!({"type":"m.room.message","origin_server_ts":42,
            "sender":"@bridge:example.org","event_id":"$event","content":{"body":"hello"}});
        let event = |value: &Value| {
            serde_json::from_value(value.clone()).map(TimelineEvent::from_plaintext)
        };
        assert_eq!(message_time(&event(&raw)?, false), Some(42));
        assert_eq!(message_time(&event(&raw)?, true), None);
        raw["type"] = json!("m.room.encrypted");
        assert_eq!(message_time(&event(&raw)?, true), Some(42));
        raw["content"]["m.relates_to"] = json!({"rel_type":"m.replace"});
        assert_eq!(message_time(&event(&raw)?, true), None);
        raw["content"] = json!({});
        raw["unsigned"] = json!({"redacted_because":{"type":"m.room.redaction"}});
        assert_eq!(message_time(&event(&raw)?, true), None);
        Ok(())
    }

    #[test]
    fn restart_restores_message_dates_independently_of_unread_state() -> Result<()> {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        ensure(&dir)?;
        let slot = dir.join("unread-first.json");
        // A pre-upgrade file can contain both an unread message and a join.
        save(
            &slot,
            &json!({"incoming":{"count":1,"latest":12},
                           "join":{"count":0,"latest":80}}),
        )?;
        let (mut f, resume) = Activity::restore(slot.clone());
        assert!(resume);
        assert_eq!(f.latest.get("incoming"), Some(&12));
        assert!(!f.latest.contains_key("join"));
        // Sending one's own message advances the date without a new badge.
        assert!(!f.incoming(
            "read",
            "me",
            &json!({"type":"m.room.message","sender":"me",
            "origin_server_ts":34,"content":{"body":"private text"}})
        ));
        f.note("read", 9);
        f.save_dates();
        let (restored, _) = Activity::restore(slot.clone());
        assert_eq!(restored.latest.get("read"), Some(&34));
        assert_eq!(restored.total(), 1);
        assert!(!restored.unread.contains_key("read"));
        assert_eq!(
            read_json::<Value>(&slot.with_extension("dates.json"))?,
            json!({"incoming":12,"read":34})
        );
        assert!(
            Activity::restore(dir.join("unread-second.json"))
                .0
                .latest
                .is_empty()
        );
        std::fs::remove_dir_all(dir).map_err(|_| crate::IO)
    }
}
