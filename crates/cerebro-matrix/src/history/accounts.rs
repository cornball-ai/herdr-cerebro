// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One reader per saved device. Only the picker and the sidebar combine
//! accounts. An action must resolve to one existing binding or ticket.
use super::{Deferred, Live, STALE};
use crate::{IO, Result, auth};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[cfg(test)]
mod tests;

const STARTING: &str = "Matrix is still connecting. Refresh in a moment.";
const DEFAULT: &str = "Choose a default account in Matrix settings.";
const UNAVAILABLE: &str = "This room’s account is unavailable. Check Matrix settings.";

#[derive(Default)]
pub struct Accounts {
    default: Option<Uuid>,
    ready: BTreeMap<Uuid, Live>,
    starting: BTreeMap<Uuid, JoinHandle<Result<Live>>>,
    failed: BTreeMap<Uuid, (&'static str, Instant)>,
    pub bars: Bars,
}

#[cfg(feature = "calls")]
use std::sync::{Arc, Mutex};
#[derive(Default, Clone)]
pub struct Bars(#[cfg(feature = "calls")] Arc<Mutex<Vec<super::CallBar>>>);

impl Bars {
    // The shared sidebar also polls builds with the call engine omitted.
    #[cfg(not(feature = "calls"))]
    pub async fn request(&self, req: &Value) -> Result<Value> {
        match req["args"][0].as_str() {
            Some("call-bar") => Ok(json!({"call":null})),
            _ => Err(STALE),
        }
    }

    // There can be only one live call. Controls and preview tickets still
    // have to pass that call's own ID and membership checks.
    #[cfg(feature = "calls")]
    pub async fn request(&self, req: &Value) -> Result<Value> {
        let bars = self.0.lock().map_err(|_| IO)?.clone();
        let mut incoming = None;
        for bar in bars {
            if req["args"][0] != "call-bar" {
                if bar.calls.lock().await.in_call() {
                    return bar.request(req).await;
                }
                continue;
            }
            let state = bar.request(req).await?;
            if state["call"].is_null() {
                continue;
            }
            if state["call"]["phase"] != "incoming" {
                return Ok(state);
            }
            incoming.get_or_insert(state);
        }
        if req["args"][0] != "call-bar" {
            return Err(STALE);
        }
        Ok(incoming.unwrap_or_else(|| json!({"call":null})))
    }
}

impl Accounts {
    // Start each store independently so an unreachable server cannot take
    // another account offline. Retain handles across request timeouts.
    pub async fn connect(&mut self, _guard: &std::fs::File) -> Result<()> {
        let (default, slots) = auth::slots()?;
        self.default = default;
        if slots.is_empty() {
            return Err(auth::MISSING);
        }
        if self
            .ready
            .keys()
            .chain(self.starting.keys())
            .any(|k| !slots.contains(k))
        {
            return Err("Saved Matrix accounts changed. Quit Cerebro and reopen it.");
        }
        self.failed.retain(|id, (message, t)| {
            slots.contains(id) && t.elapsed() < auth::retry_after(message, 30)
        });
        for slot in slots {
            if self.ready.contains_key(&slot) || self.failed.contains_key(&slot) {
                continue;
            }
            self.starting.entry(slot).or_insert_with(|| {
                tokio::spawn(async move {
                    let (desktop, initial) = auth::connect(slot).await?;
                    let live = Live::start(desktop, initial)?;
                    live.track_keys().await;
                    Ok(live)
                })
            });
        }
        let start = Instant::now();
        loop {
            while let Some((&id, _)) = self.starting.iter().find(|(_, task)| task.is_finished()) {
                match self
                    .starting
                    .remove(&id)
                    .ok_or(IO)?
                    .await
                    .unwrap_or(Err(IO))
                {
                    Ok(live) => self.insert(live)?,
                    Err(e) => {
                        self.failed.insert(id, (e, Instant::now()));
                    }
                }
            }
            if !self.ready.is_empty()
                || self.starting.is_empty()
                || start.elapsed() >= Duration::from_secs(8)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        Ok(())
    }

    fn insert(&mut self, live: Live) -> Result<()> {
        #[cfg(feature = "calls")]
        self.bars.0.lock().map_err(|_| IO)?.push(live.bar.clone());
        self.ready.insert(live.desktop.slot, live);
        Ok(())
    }

    pub async fn in_call(&self) -> bool {
        #[cfg(feature = "calls")]
        for live in self.ready.values() {
            if live.in_call().await {
                return true;
            }
        }
        false
    }

    pub fn settings(&mut self, result: &mut Value, op: &str) {
        let selected = result["active"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok());
        if let Some(entries) = result["accounts"].as_array_mut() {
            for entry in entries {
                let Ok(slot) = serde_json::from_value::<Uuid>(entry["id"].clone()) else {
                    continue;
                };
                if let Some(live) = self.ready.get_mut(&slot) {
                    entry["trusted"] = json!(crate::verification::trusted(&live.desktop.client));
                    entry["verifying"] = json!(live.desktop.verification.pending().is_some());
                    if op == "links" && selected == Some(slot) {
                        live.refresh_previews();
                    }
                    entry["status"] = json!(live.feed.lock().map_or("Offline", |f| {
                        if f.offline {
                            f.sync_issue.unwrap_or("Offline")
                        } else {
                            "Connected"
                        }
                    }));
                } else if let Some((message, _)) = self.failed.get(&slot) {
                    entry["status"] = json!(message);
                } else {
                    entry["status"] = json!("Connecting…");
                }
            }
        }
    }

    pub async fn verification(&mut self, body: &Value) -> Result<Value> {
        let token = body["token"]
            .as_str()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| STALE)?;
        let selected = if body.get("slot").is_some() {
            Some(serde_json::from_value::<Uuid>(body["slot"].clone()).map_err(|_| STALE)?)
        } else {
            None
        };
        if body["choice"] == "start" && selected.is_none() {
            return Err(STALE);
        }
        // Only a manual retry may shorten the backoff for this one account.
        // Never replay a verification decision or create another sync loop.
        if body["retry"] == true {
            let slot = selected.ok_or(STALE)?;
            if token.is_some() || body.get("choice").is_some() {
                return Err(STALE);
            }
            if self.failed.remove(&slot).is_some() {
                return Err(STARTING);
            }
            if let Some(live) = self.ready.get(&slot)
                && let Some(retry) = live.feed.lock().map_err(|_| IO)?.retry_sync.take()
            {
                retry.notify_one();
                return Err(STARTING);
            }
        }
        let pending = self.ready.iter_mut().find_map(|(slot, live)| {
            if selected.is_some_and(|id| id != *slot) {
                return None;
            }
            let id = live.desktop.verification.pending()?;
            (token.is_none() || token == Some(id)).then_some(*slot)
        });
        if token.is_some() && pending.is_none() {
            return Err(STALE);
        }
        let slot = selected.or(pending).or(self.default).ok_or(DEFAULT)?;
        if let Some((reason, _)) = self.failed.get(&slot) {
            return Err(*reason);
        }
        if self.starting.contains_key(&slot) {
            return Err(STARTING);
        }
        let live = self
            .ready
            .get_mut(&slot)
            .ok_or("Choose a saved account in Matrix settings.")?;
        let issue = live.feed.lock().map_err(|_| IO)?.sync_issue;
        // Keep a pending comparison visible over a transient network failure.
        if let Some(reason) = issue
            && (auth::session_error(reason) || pending.is_none())
        {
            return Err(reason);
        }
        live.verification(body).await
    }

    fn badge(&mut self) -> Result<Value> {
        let mut result = json!({"activity":{},"unread":0,"verification":null,"verifySlot":null});
        for live in self.ready.values_mut() {
            let feed = live.feed.lock().map_err(|_| IO)?;
            let pending = live.desktop.verification.notification();
            verification_target(
                &mut result,
                live.desktop.slot,
                pending,
                crate::verification::trusted(&live.desktop.client),
            );
            merge_badge(&mut result, live.activity(&feed), feed.total());
        }
        Ok(result)
    }

    async fn catalog(&mut self) -> Result<Value> {
        let mut lists = Vec::new();
        for live in self.ready.values_mut() {
            lists.push(live.catalog(None).await?);
        }
        Ok(combine(
            lists,
            self.default,
            self.starting.len(),
            self.failed.len(),
        ))
    }

    async fn route(&self, action: &str, space: &str, tab: &str, key: &str) -> Result<Uuid> {
        let token = Uuid::parse_str(key).ok();
        let mut found = None;
        for (&id, live) in &self.ready {
            let owns = match action {
                "open" => token.is_some_and(|k| live.choices.contains_key(&k)),
                "accept" | "decline" => token.is_some_and(|k| live.invitations.contains_key(&k)),
                "open-unread" => live
                    .feed
                    .lock()
                    .map_err(|_| IO)?
                    .unread
                    .values()
                    .any(|u| Some(u.handle) == token),
                #[cfg(feature = "calls")]
                "open-call" => live.bar.calls.lock().await.incoming_room(key).is_ok(),
                #[cfg(not(feature = "calls"))]
                "open-call" => false,
                _ => live
                    .links
                    .iter()
                    .any(|link| live.matches(&link.path(&live.dir), space, tab)),
            };
            if owns && found.replace(id).is_some() {
                return Err(STALE);
            }
        }
        found.ok_or(if self.starting.is_empty() {
            UNAVAILABLE
        } else {
            STARTING
        })
    }

    pub async fn request(&mut self, req: &Value, deferred: &mut Option<Deferred>) -> Result<Value> {
        // Verification resolves its own slot even when no account is online.
        if self.ready.is_empty() {
            return Err(self.failed.values().next().map_or(STARTING, |e| e.0));
        }
        let args = &req["args"];
        let arg = |i: usize| args[i].as_str().ok_or(STALE);
        let (action, space, tab, key) = (arg(0)?, arg(1)?, arg(2)?, arg(3)?);
        if action == "badge" && space == "sidebar" && tab == "activity" {
            return self.badge();
        }
        let primary = self
            .ready
            .values()
            .any(|live| live.matches(&live.dir.join("space.json"), space, tab));
        let picker = space == "picker" && tab == "overlay";
        if action == "list" && key.is_empty() && (picker || primary) {
            return self.catalog().await;
        }
        if action == "audio" && self.in_call().await {
            return Err("Finish the current call first.");
        }
        let slot = match action {
            "room-create" | "room-search" | "mirror-owner" | "mirror-verify" => {
                self.default.ok_or(DEFAULT)?
            }
            _ => match self.route(action, space, tab, key).await {
                Ok(slot) => slot,
                Err(UNAVAILABLE | STARTING)
                    if primary
                        && action == "state"
                        && self
                            .ready
                            .values()
                            .all(|live| !live.dir.join("direct.json").exists()) =>
                {
                    return self.catalog().await;
                }
                Err(e) => return Err(e),
            },
        };
        let live = self.ready.get_mut(&slot).ok_or(UNAVAILABLE)?;
        let mut data = live.request(req, deferred).await?;
        if data.get("choices").is_some() {
            let mut all = self.catalog().await?;
            all["notice"] = data["notice"].take();
            return Ok(all);
        }
        if data.get("items").is_some() {
            data["account"] = json!(live.desktop.client.user_id());
            data["slot"] = json!(slot);
        }
        if data.get("activity").is_some() {
            let mut badge = self.badge()?;
            data["activity"] = badge["activity"].take();
            data["unread"] = badge["unread"].take();
        }
        Ok(data)
    }
}

// Keep account identity and emoji out of the sidebar. Any active request
// takes precedence over a reminder, even on a non-default account.
fn verification_target(
    total: &mut Value,
    slot: Uuid,
    pending: Option<(Uuid, bool)>,
    trusted: Option<bool>,
) {
    if let Some((token, incoming)) = pending {
        if total["verification"].is_null() || (incoming && total["incoming"] != true) {
            total["verifySlot"] = json!(slot);
            total["verification"] = json!(token);
            total["incoming"] = json!(incoming);
        }
    } else if total["verifySlot"].is_null() && trusted == Some(false) {
        total["verifySlot"] = json!(slot);
    }
}

fn merge_badge(total: &mut Value, activity: Value, unread: u64) {
    total["unread"] = json!(total["unread"].as_u64().unwrap_or(0).saturating_add(unread));
    if let Value::Object(entries) = activity {
        for (key, value) in entries {
            if key == "unread-invites" && total["activity"].get(&key).is_some() {
                let count = &mut total["activity"][&key][2]["unread"];
                *count = json!(
                    count
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_add(value[2]["unread"].as_u64().unwrap_or(0))
                );
            } else {
                total["activity"][&key] = value;
            }
        }
    }
}

fn combine(lists: Vec<Value>, default: Option<Uuid>, starting: usize, failed: usize) -> Value {
    let mut choices = Vec::new();
    let mut invites = Vec::new();
    let count = lists.len();
    let mut result = json!({"connecting":starting,"unavailable":failed,"connected":count});
    for mut list in lists {
        if default.is_some_and(|id| list["slot"] == id.to_string()) {
            result["account"] = list["account"].clone();
            result["slot"] = list["slot"].clone();
        }
        for (field, items) in [("choices", &mut choices), ("invitations", &mut invites)] {
            if let Value::Array(rows) = list[field].take() {
                for mut row in rows {
                    row["account"] = list["account"].clone();
                    row["slot"] = list["slot"].clone();
                    if let Some(search) = row["search"].as_array_mut() {
                        search.push(list["account"].clone());
                    }
                    items.push(row);
                }
            }
        }
    }
    choices.sort_by_cached_key(|row| {
        std::cmp::Reverse((
            row["unread"].as_u64().unwrap_or(0) > 0,
            row["latest"].as_u64().unwrap_or(0),
        ))
    });
    result["choices"] = Value::Array(choices);
    result["invitations"] = Value::Array(invites);
    result
}
