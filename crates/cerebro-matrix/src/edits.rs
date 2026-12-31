// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Resolve edits after decryption and before rendering, including reply previews.
//! The sender, time, relation and event ID always belong to the original.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub struct Replacement<'a> {
    pub id: &'a str,
    pub text: &'a str,
    pub content: &'a Value,
    at: u64,
}

pub fn index<'a>(
    events: &'a [Value],
    redacted: &HashSet<&str>,
) -> HashMap<&'a str, Replacement<'a>> {
    let originals: HashMap<_, _> = events
        .iter()
        .filter_map(|e| {
            let id = e["event_id"].as_str()?;
            (e["type"] == "m.room.message"
                && !redacted.contains(id)
                && e["unsigned"]["redacted_because"].is_null()
                && e["content"]["m.relates_to"]["rel_type"] != "m.replace"
                && e["content"]["body"].is_string())
            .then_some((id, e))
        })
        .collect();
    let mut edits: HashMap<_, Replacement<'a>> = HashMap::new();
    for e in events {
        let c = &e["content"];
        let rel = &c["m.relates_to"];
        if e["type"] != "m.room.message"
            || rel["rel_type"] != "m.replace"
            || !e["unsigned"]["redacted_because"].is_null()
        {
            continue;
        }
        let (Some(id), Some(target), Some(at), Some(sender), Some(text)) = (
            e["event_id"].as_str(),
            rel["event_id"].as_str(),
            e["origin_server_ts"].as_u64(),
            e["sender"].as_str(),
            c["m.new_content"]["body"].as_str(),
        ) else {
            continue;
        };
        let Some(origin) = originals.get(target) else {
            continue;
        };
        let kind = &origin["content"]["msgtype"];
        if redacted.contains(id)
            || origin["sender"] != sender
            || origin["room_id"] != e["room_id"]
            || !matches!(kind.as_str(), Some("m.text" | "m.notice" | "m.emote"))
            || c["m.new_content"]["msgtype"] != *kind
            || edits
                .get(target)
                .is_some_and(|prior| (prior.at, prior.id) >= (at, id))
        {
            continue;
        }
        edits.insert(
            target,
            Replacement {
                id,
                text,
                content: &c["m.new_content"],
                at,
            },
        );
    }
    edits
}
