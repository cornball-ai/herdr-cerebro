// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Keep at most five pages of events in memory. Older and newer windows
//! overlap by four pages so the reader can stay on the same message.

use super::{Binding, Page, STALE, Speakers, UNAVAILABLE};
use crate::Result;
use matrix_sdk::{Room, room::MessagesOptions};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use uuid::Uuid;

pub(super) const WIDTH: u64 = 5;
const LIMIT: u32 = 80;

#[derive(Default)]
struct Batch {
    events: Vec<Value>,
    end: Option<String>,
    bytes: usize,
}

impl Batch {
    fn contains_target(&self, target: Option<&str>) -> bool {
        target.is_some_and(|id| self.events.iter().any(|e| e["event_id"] == id))
    }
    async fn fetch(room: &Room, encrypted: bool, from: Option<String>) -> Result<Self> {
        let mut query = MessagesOptions::backward();
        query.limit = LIMIT.into();
        query.from = from.clone();
        let page = room.messages(query).await.map_err(|_| UNAVAILABLE)?;
        // A server may return an empty page with a usable continuation.
        let end = page.end.filter(|s| {
            !s.is_empty() && s.len() <= 4096 && Some(s) != from.as_ref() && s != &page.start
        });
        let mut batch = Self {
            end,
            ..Self::default()
        };
        for ev in &page.chunk {
            let raw = ev.raw().json().get();
            let Ok(event) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            if encrypted && event["type"] == "m.room.message" && ev.encryption_info().is_none() {
                continue;
            }
            batch.bytes += raw.len();
            batch.events.push(event);
        }
        Ok(batch)
    }
}

#[derive(Default)]
pub(super) struct Pager {
    // These opaque server tokens stay in this worker, scoped to one binding.
    starts: HashMap<Uuid, BTreeMap<u64, String>>,
    saved: Option<Window>,
}

#[derive(Default)]
pub(super) struct Window {
    scope: Uuid,
    revision: u64,
    depth: u64,
    from: Option<String>,
    batches: VecDeque<Batch>,
}

impl Pager {
    pub(super) fn start(&self, scope: Uuid, depth: u64) -> Result<Option<String>> {
        match depth {
            0 => Err(STALE),
            1..=WIDTH => Ok(None),
            _ => self
                .starts
                .get(&scope)
                .and_then(|starts| starts.get(&depth))
                .cloned()
                .map(Some)
                .ok_or(STALE),
        }
    }

    // Actions always re-fetch the exact window before validating their target.
    pub(super) fn fresh(&self, scope: Uuid, depth: u64) -> Result<Window> {
        Ok(Window {
            scope,
            depth,
            from: self.start(scope, depth)?,
            ..Window::default()
        })
    }

    fn begin(&mut self, scope: Uuid, revision: u64, depth: u64) -> Result<Window> {
        let mut window = self.fresh(scope, depth)?;
        window.revision = revision;
        if let Some(prev) = self.saved.take()
            && prev.scope == scope
            && prev.revision == revision
            && prev.depth.checked_add(1) == Some(depth)
        {
            window.batches = prev.batches;
            if depth > WIDTH {
                window.batches.pop_front();
            }
        }
        Ok(window)
    }

    fn remember(&mut self, w: Window) {
        if w.depth >= WIDTH
            && let Some(next) = w.batches.front().and_then(|p| p.end.clone())
        {
            let starts = self.starts.entry(w.scope).or_default();
            starts.insert(w.depth + 1, next);
            // Bound the trail even for a very long session.
            if starts.len() > 1024 {
                starts.pop_first();
            }
        }
        if w.batches.iter().map(|b| b.bytes).sum::<usize>() <= 4 * 1024 * 1024 {
            self.saved = Some(w);
        }
    }

    pub(super) async fn read(
        &mut self,
        room: &Room,
        b: &Binding,
        revision: u64,
        depth: u64,
    ) -> Result<Page> {
        let mut w = self.begin(b.draft_key(), revision, depth)?;
        let mut page = w.read(room, b, None).await?;
        page.readers = super::readers::Readers::new(
            b.draft_key(),
            w.batches.iter().flat_map(|p| &p.events).rev(),
            &page.items,
        );
        self.remember(w);
        Ok(page)
    }
}

impl Window {
    async fn read(&mut self, room: &Room, b: &Binding, target: Option<&str>) -> Result<Page> {
        while self.batches.len() < self.depth.min(WIDTH) as usize {
            let from = match self.batches.back() {
                None => self.from.clone(),
                Some(batch) if batch.end.is_none() => break,
                Some(batch) => batch.end.clone(),
            };
            let mut batch = Batch::fetch(room, b.encrypted, from).await?;
            if batch.end == self.from || self.batches.iter().any(|p| p.end == batch.end) {
                batch.end = None;
            }
            // Reactions, edits and redactions follow their target. Fetch newest
            // first and keep the entire batch containing the target. Only use
            // this shortcut for one-off reactions, never for the saved window.
            let found = batch.contains_target(target);
            self.batches.push_back(batch);
            if found {
                break;
            }
        }
        // Resolve edits, replies and reactions across page boundaries.
        let events = self
            .batches
            .iter()
            .flat_map(|p| &p.events)
            .rev()
            .cloned()
            .collect::<Vec<_>>();
        let speakers = Speakers::in_room(room, b.encrypted, &b.peer).await;
        let mut page = Page::from_events(&events, b, &speakers);
        page.more = self.batches.back().is_some_and(|p| p.end.is_some());
        Ok(page)
    }

    pub(super) async fn verify(mut self, room: &Room, b: &Binding) -> Result<Page> {
        self.read(room, b, None).await
    }

    pub(super) async fn for_reaction(
        mut self,
        room: &Room,
        b: &Binding,
        target: &str,
    ) -> Result<Page> {
        self.read(room, b, Some(target)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaction_fetch_stops_only_at_the_target() {
        let mut batch = Batch {
            events: vec![
                serde_json::json!({"event_id":"$reaction","content":{"m.relates_to":{"event_id":"$target"}}}),
                serde_json::json!({"event_id":"$other"}),
            ],
            ..Batch::default()
        };
        assert!(!batch.contains_target(Some("$target")));
        batch.events.push(serde_json::json!({"event_id":"$target"}));
        assert!(batch.contains_target(Some("$target")));
        assert!(!batch.contains_target(None));
    }

    #[test]
    fn scroll_beyond_five_pages_with_one_fetch_and_bound_cache() -> Result<()> {
        let scope = Uuid::new_v4();
        let mut pager = Pager::default();
        for depth in 1..=12 {
            let mut window = pager.begin(scope, 3, depth)?;
            assert_eq!(window.batches.len() as u64, (depth - 1).min(WIDTH - 1));
            assert_eq!(
                window.from,
                depth.checked_sub(WIDTH + 1).map(|i| (i + 1).to_string())
            );
            window.batches.push_back(Batch {
                end: Some(depth.to_string()),
                ..Batch::default()
            });
            pager.remember(window);
        }
        let back = pager.begin(scope, 3, 11)?;
        assert_eq!(back.from.as_deref(), Some("6"));
        assert!(back.batches.is_empty());
        assert!(pager.fresh(scope, 13)?.batches.is_empty());
        assert!(pager.fresh(Uuid::new_v4(), 11).is_err());
        assert!(pager.fresh(scope, 14).is_err());
        Ok(())
    }

    #[test]
    fn never_reuse_events_after_a_sync_change_or_room_switch() -> Result<()> {
        let mut pager = Pager::default();
        let scope = Uuid::new_v4();
        for (next, rev) in [(scope, 2), (Uuid::new_v4(), 1)] {
            let mut w = pager.begin(scope, 1, 1)?;
            w.batches.push_back(Batch::default());
            pager.remember(w);
            assert!(pager.begin(next, rev, 2)?.batches.is_empty());
        }
        Ok(())
    }
}
