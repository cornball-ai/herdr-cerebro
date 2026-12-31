// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cross-device read markers for the Matrix reader.

use super::{Activity, Feed, Unread};
use matrix_sdk::{
    Client, Room,
    room::{MessagesOptions, Receipts},
    ruma::{
        EventId, OwnedEventId, RoomId,
        events::{
            fully_read::FullyReadEventContent,
            receipt::{ReceiptThread, ReceiptType},
        },
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};
use uuid::Uuid;

// The mod echoes an opaque token, never an event ID of its choosing. Even
// two fetches at the same sync revision can return different last rows.
pub(super) struct View {
    revision: String,
    pub(super) token: String,
    pub(super) event: Option<OwnedEventId>,
}

impl View {
    pub(super) fn new(revision: String, result: &Value) -> Self {
        let event = result["items"]
            .as_array()
            .and_then(|rows| rows.last())
            .filter(|row| row["locked"] != true)
            .and_then(|row| row["event"].as_str())
            .and_then(|id| EventId::parse(id).ok());
        Self {
            revision,
            token: Uuid::new_v4().to_string(),
            event,
        }
    }

    pub(super) fn matches(&self, revision: &str, token: &str) -> bool {
        self.revision == revision && self.token == token
    }
}

// Serialize per room so a slow response cannot roll a newer read marker
// backwards. A burst of displayed messages needs only the latest position.
#[derive(Default)]
pub(super) struct Outgoing {
    sent: Option<OwnedEventId>,
    pending: Option<OwnedEventId>,
    retry: Option<(OwnedEventId, Instant)>,
}

impl Outgoing {
    fn enqueue(&mut self, target: &OwnedEventId, now: Instant) -> bool {
        if let Some((failed, after)) = &self.retry
            && failed == target
            && now < *after
        {
            return false;
        }
        if self.pending.as_ref().or(self.sent.as_ref()) == Some(target) {
            return false;
        }
        self.pending.replace(target.clone()).is_none()
    }

    fn finish(&mut self, target: OwnedEventId, success: bool) -> Option<OwnedEventId> {
        if self.pending.as_ref() == Some(&target) {
            self.pending = None;
        }
        if success {
            self.sent = Some(target);
            self.retry = None;
        } else {
            self.retry = Some((target, Instant::now() + Duration::from_secs(30)));
        }
        self.pending.clone()
    }
}

fn private_marker(event: OwnedEventId) -> Receipts {
    Receipts::new()
        .fully_read_marker(event.clone())
        .private_read_receipt(event)
}

impl Activity {
    // Seeing a placeholder clears its local alert. Only a readable message
    // can serve as a private Matrix receipt target.
    pub(super) fn seen<'a>(
        &mut self,
        room: &str,
        displayed: &str,
        view: &'a View,
    ) -> crate::Result<Option<&'a OwnedEventId>> {
        if displayed != view.token {
            return Ok(None);
        }
        if self.unread.remove(room).is_some() {
            self.persist()?;
        }
        Ok(view.event.as_ref().filter(|_| !self.offline))
    }

    pub(super) fn queue_receipt(&mut self, feed: &Feed, room: &Room, target: &OwnedEventId) {
        let id = room.room_id().to_string();
        if !self
            .outgoing
            .entry(id.clone())
            .or_default()
            .enqueue(target, Instant::now())
        {
            return;
        }
        let (room, feed, mut target) = (room.clone(), feed.clone(), target.clone());
        tokio::spawn(async move {
            loop {
                let send = room.send_multiple_receipts(private_marker(target.clone()));
                let success = tokio::time::timeout(Duration::from_secs(10), send)
                    .await
                    .is_ok_and(|r| r.is_ok());
                // A failed marker can be retried by a later focused poll.
                // Never block the reader or clear unread messages on completion.
                let Ok(mut f) = feed.lock() else { return };
                let Some(outgoing) = f.outgoing.get_mut(&id) else {
                    return;
                };
                let Some(next) = outgoing.finish(target, success) else {
                    return;
                };
                target = next;
            }
        });
    }
}

// Keep a bounded suffix in sync order. A receipt can land on an edit,
// reaction or our own reply. None of those events adds an unread message.
const WINDOW: usize = 400;

#[derive(Serialize, Deserialize)]
pub(super) struct Position {
    event: OwnedEventId,
    // Only messages still contributing to the badge have a scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}

impl Unread {
    pub(super) fn knows(&self, id: &str) -> bool {
        self.positions.iter().any(|p| p.event.as_str() == id)
    }

    pub(super) fn record(&mut self, raw: &Value, incoming: bool) -> bool {
        let Some(event) = raw["event_id"]
            .as_str()
            .and_then(|id| EventId::parse(id).ok())
        else {
            return false;
        };
        let scope = incoming.then(|| {
            let rel = &raw["content"]["m.relates_to"];
            if rel["rel_type"] == "m.thread"
                && let Some(root) = rel["event_id"].as_str()
                && EventId::parse(root).is_ok()
            {
                root.to_owned()
            } else {
                "main".to_owned()
            }
        });
        while self.positions.len() >= WINDOW {
            self.positions.pop_front();
        }
        self.positions.push_back(Position { event, scope });
        true
    }
}

// Old counters have no event IDs. As in Cerebro2, ask for one event when
// establishing the room head. The SDK's latest-event tracker is optional.
// Only run for unmatched counters, off the sync and panel request paths.
pub(super) async fn restore_positions(client: Client, feed: Feed) {
    let legacy: Vec<_> = match feed.lock() {
        Ok(f) => f
            .unread
            .iter()
            .filter(|(_, row)| row.count > 0 && row.positions.is_empty())
            .filter_map(|(id, row)| Some((RoomId::parse(id).ok()?, row.latest, row.handle)))
            .collect(),
        Err(_) => return,
    };
    let mut changed = false;
    for (id, latest, handle) in legacy {
        let Some(room) = client.get_room(&id) else {
            continue;
        };
        let mut query = MessagesOptions::backward();
        query.limit = 1u32.into();
        let Ok(Ok(page)) = tokio::time::timeout(Duration::from_secs(8), room.messages(query)).await
        else {
            continue;
        };
        let Some(event) = page.chunk.first() else {
            continue;
        };
        let Some(head) = event.event_id() else {
            continue;
        };
        if event.timestamp().map(|t| u64::from(t.0)) != Some(latest) {
            continue;
        }
        let counts = room.unread_notification_counts();
        let read = counts.notification_count == 0
            && counts.highlight_count == 0
            && cached_read(&room, head).await;
        let Ok(mut f) = feed.lock() else { return };
        // The user may have opened the room or sync may have moved ahead.
        if let Some(row) = f.unread.get_mut(id.as_str())
            && row.handle == handle
            && row.positions.is_empty()
            && row.latest == latest
        {
            // Preserve the old total until a room-wide marker reaches the head.
            row.positions.push_back(Position {
                event: head.to_owned(),
                scope: None,
            });
            if read {
                f.unread.remove(id.as_str());
            }
            changed = true;
        }
    }
    if changed
        && let Ok(f) = feed.lock()
        && f.persist().is_err()
    {
        eprintln!("Unable to save restored Matrix read positions.");
    }
}

async fn cached_read(room: &Room, head: &EventId) -> bool {
    if let Ok(Some(marker)) = room.account_data_static::<FullyReadEventContent>().await
        && let Ok(marker) = marker.deserialize()
        && marker.content.event_id == head
    {
        return true;
    }
    for kind in [ReceiptType::Read, ReceiptType::ReadPrivate] {
        if let Ok(Some((id, _))) = room
            .load_user_receipt(kind, &ReceiptThread::Unthreaded, room.own_user_id())
            .await
            && id == head
        {
            return true;
        }
    }
    false
}

impl Activity {
    pub(super) fn receipts(&mut self, room: &str, owner: &str, content: &Value) -> bool {
        let Some(events) = content.as_object() else {
            return false;
        };
        let mut changed = false;
        if events.values().any(|entry| {
            entry["m.read"]
                .as_object()
                .is_some_and(|public| public.keys().any(|id| id != owner))
        }) {
            *self.reader_epochs.entry(room.to_owned()).or_default() += 1;
        }
        for (event, receipts) in events {
            for kind in ["m.read", "m.read.private"] {
                let Some(receipt) = receipts[kind][owner].as_object() else {
                    continue;
                };
                let scope = match receipt.get("thread_id") {
                    None => None,
                    Some(Value::String(id)) => Some(id.as_str()),
                    _ => continue,
                };
                changed |= self.read_through(room, event, scope);
            }
        }
        changed
    }

    // Receipt timestamps measure when a device read something, not which
    // messages it saw. Never guess an order for an unknown target.
    pub(super) fn read_through(&mut self, room: &str, event: &str, scope: Option<&str>) -> bool {
        let Some(row) = self.unread.get_mut(room) else {
            return false;
        };
        let Some(index) = row.positions.iter().position(|p| p.event.as_str() == event) else {
            return false;
        };
        if let Some(scope) = scope {
            let before = row.count;
            for p in row.positions.iter_mut().take(index + 1) {
                if p.scope.as_deref() == Some(scope) {
                    p.scope = None;
                    row.count = row.count.saturating_sub(1);
                }
            }
            if row.count == before {
                return false;
            }
        } else {
            // A room-wide read also covers the prefix older than the window.
            row.positions.drain(..=index);
            row.count = row.positions.iter().filter(|p| p.scope.is_some()).count() as u64;
        }
        if row.count == 0 {
            self.unread.remove(room);
        }
        true
    }
}

#[cfg(test)]
mod tests;
