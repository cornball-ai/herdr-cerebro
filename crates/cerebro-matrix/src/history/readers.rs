// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Other people's public Matrix read positions. The SDK already stores these.
//! Never infer them from typing, message delivery or our private read markers.

use super::{Room, Senders, Value, json, sender_label};
use matrix_sdk::ruma::{
    EventId, OwnedEventId, OwnedUserId,
    events::receipt::{ReceiptThread, ReceiptType},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tokio::task::JoinHandle;

struct Target {
    event: OwnedEventId,
    row: String,
    author: String,
    scope: ReceiptThread,
}

// History comes in timeline order. A receipt for a hidden reaction or edit
// covers the preceding visible message, never a later message. Keep thread
// positions separate, even where the UI shows one combined timeline.
fn targets<'a>(events: impl Iterator<Item = &'a Value>, items: &[Value]) -> Vec<Target> {
    let rows: HashMap<_, _> = items
        .iter()
        .filter_map(|item| Some((item["event"].as_str()?, item)))
        .collect();
    let mut previous = HashMap::new();
    let mut result = Vec::new();
    for event in events {
        let Some(id) = event["event_id"].as_str() else {
            continue;
        };
        let Ok(key) = EventId::parse(id) else {
            continue;
        };
        let rel = &event["content"]["m.relates_to"];
        let root = if rel["rel_type"] == "m.thread" {
            rel["event_id"].as_str()
        } else {
            rel["event_id"]
                .as_str()
                .and_then(|target| rows.get(target))
                .and_then(|parent| parent["thread"].as_str())
        };
        let scope = match root {
            None => ReceiptThread::Main,
            Some(root) => match EventId::parse(root) {
                Ok(root) => ReceiptThread::Thread(root),
                Err(_) => continue,
            },
        };
        if let Some(item) = rows.get(id) {
            if item["locked"] == true || item["tool"] == true {
                previous.remove(&scope);
                continue;
            }
            previous.insert(
                scope.clone(),
                (id, item["sender"].as_str().unwrap_or_default()),
            );
        }
        if let Some(&(row, author)) = previous.get(&scope) {
            result.push(Target {
                event: key,
                row: row.into(),
                author: author.into(),
                scope,
            });
        }
    }
    result
}

#[derive(Default)]
struct Snapshot {
    rows: Value,
    photos: Senders,
}

async fn load(room: Room, peer: String, targets: Arc<[Target]>) -> Snapshot {
    let mut latest = HashSet::new();
    let mut rows = json!({});
    let mut photos = Vec::new();
    // Query only the indexed SDK store, newest first. A reader can have
    // both a legacy and a scoped position. Display them once per scope.
    let mut profiles = 0;
    for t in targets.iter().rev() {
        for thread in [&ReceiptThread::Unthreaded, &t.scope] {
            let Ok(mut readers) = room
                .load_event_receipts(ReceiptType::Read, thread, &t.event)
                .await
            else {
                continue;
            };
            readers.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            for (id, _) in readers {
                if id == room.own_user_id()
                    || (!peer.is_empty() && id.as_str() != peer)
                    || !latest.insert((id.clone(), &t.scope))
                    || id.as_str() == t.author
                {
                    continue;
                }
                let row = &mut rows[&t.row];
                if row.is_null() {
                    *row = json!({"count":0,"people":[]});
                }
                let count = row["count"].as_u64().unwrap_or(0) + 1;
                row["count"] = json!(count);
                if count > 8 || profiles >= 80 {
                    continue;
                }
                profiles += 1;
                let name = profile(&room, &id, count <= 3, &mut photos).await;
                if let Some(people) = row["people"].as_array_mut() {
                    people.push(json!({"name":name,"id":id}));
                }
            }
        }
    }
    Snapshot { rows, photos }
}

async fn profile(room: &Room, id: &OwnedUserId, photo: bool, photos: &mut Senders) -> String {
    let Ok(Some(member)) = room.get_member_no_sync(id).await else {
        return id.to_string();
    };
    if photo && let Some(uri) = member.avatar_url().filter(|u| u.is_valid()) {
        photos.push((id.to_string(), uri.to_owned()));
    }
    let name = sender_label(
        id.as_str(),
        member.display_name().unwrap_or_default(),
        member.name_ambiguous(),
    );
    if name.eq_ignore_ascii_case("You") {
        format!("{name} ({id})")
    } else {
        name
    }
}

#[derive(Default)]
pub(super) struct Readers {
    events: Arc<[Target]>,
    binding: uuid::Uuid,
    epoch: Option<u64>,
    pending: Option<JoinHandle<Snapshot>>,
    started: Option<std::time::Instant>,
    last: Snapshot,
}

impl Readers {
    pub(super) fn new<'a>(
        binding: uuid::Uuid,
        events: impl Iterator<Item = &'a Value>,
        items: &[Value],
    ) -> Self {
        Self {
            binding,
            events: targets(events, items).into(),
            epoch: None,
            pending: None,
            started: None,
            last: Snapshot::default(),
        }
    }

    // Keep visible readers while the next lookup runs. Never carry a result
    // across a change of recipient, encryption state or account.
    pub(super) fn inherit(&mut self, old: &mut Self) {
        if self.binding == old.binding {
            self.last = std::mem::take(&mut old.last);
            self.pending = old.pending.take();
            self.started = old.started;
            self.trim();
        }
    }

    fn trim(&mut self) {
        if let Some(rows) = self.last.rows.as_object_mut() {
            let visible: HashSet<_> = self.events.iter().map(|t| t.row.as_str()).collect();
            rows.retain(|id, _| visible.contains(id.as_str()));
            let shown: HashSet<_> = rows
                .values()
                .flat_map(|r| r["people"].as_array().into_iter().flatten().take(3))
                .filter_map(|p| p["id"].as_str())
                .collect();
            self.last
                .photos
                .retain(|(id, _)| shown.contains(id.as_str()));
        }
    }

    // Coalesce receipt bursts. A five-page window can require up to 800
    // local lookups. A small DM can refresh on the next normal panel poll.
    fn due(&self, epoch: u64) -> bool {
        if self.events.is_empty() || self.pending.is_some() || self.epoch == Some(epoch) {
            return false;
        }
        self.events.len() <= 80 || self.started.is_none_or(|at| at.elapsed().as_secs() >= 6)
    }

    // Receipt-only syncs never invalidate history or mark a room read.
    pub(super) async fn snapshot(
        &mut self,
        room: &Room,
        peer: &str,
        epoch: u64,
        photos: &mut Senders,
    ) -> Value {
        if self.pending.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(job) = self.pending.take()
            && let Ok(next) = job.await
        {
            self.last = next;
            self.trim();
        }
        if self.due(epoch) {
            self.epoch = Some(epoch);
            self.started = Some(std::time::Instant::now());
            self.pending = Some(tokio::spawn(load(
                room.clone(),
                peer.to_owned(),
                self.events.clone(),
            )));
        }
        photos.extend(self.last.photos.iter().cloned());
        self.last.rows.clone()
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        if let Some(job) = &self.pending {
            job.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    #[test]
    fn large_histories_coalesce_refreshes_and_prune_departed_rows() {
        let id = Uuid::new_v4();
        let events: Vec<_> = (0..160)
            .map(|n| json!({"event_id":format!("$e{n}")}))
            .collect();
        let mut rows = vec![json!({"event":"$e0"}), json!({"event":"$e50"})];
        let mut old = Readers::new(id, events.iter(), &rows);
        assert!(old.due(0));
        old.started = Some(Instant::now());
        old.last.rows = json!({"$e0":{"count":3},"$e50":{"count":1}});
        rows.remove(0);
        let mut new = Readers::new(id, events.iter(), &rows);
        new.inherit(&mut old);
        assert!(new.last.rows["$e0"].is_null());
        assert_eq!(new.last.rows["$e50"]["count"], 1);
        assert!(!new.due(1));
        new.started = Instant::now().checked_sub(Duration::from_secs(7));
        assert!(new.due(2));
        new.epoch = Some(2);
        assert!(!new.due(2));
    }

    #[test]
    fn private_and_own_receipts_never_refresh_other_peoples_positions() {
        let mut feed = super::super::Activity::default();
        let room = "!room:example.org";
        let owner = "@owner:example.org";
        let receipts = json!({"$a":{"m.read.private":{"@other:example.org":{}},
            "m.read":{(owner):{}}}});
        assert!(!feed.receipts(room, owner, &receipts));
        assert!(feed.reader_epochs.is_empty());
        assert!(feed.revisions.is_empty());
    }
}
