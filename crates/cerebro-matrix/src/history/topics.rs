// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Binding, Room, Speakers, Value, json, row};
use matrix_sdk::ruma::{EventId, OwnedEventId};
use std::time::Duration;
use tokio::{sync::watch, task::JoinHandle};

pub(super) fn excerpt(item: &Value) -> String {
    item["text"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(100)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn preview(item: &Value) -> Value {
    json!({"text":excerpt(item),"mine":item["mine"],"sender":item["sender"]})
}

// A Matrix reply can refer to a question far outside the current window.
// Look up only that event. Never page, mark it read or admit it as a target
// for actions on the current page.
fn question(raw: &str, decrypted: bool, b: &Binding, id: &EventId) -> Option<Value> {
    if b.peer.is_empty() || (b.encrypted && !decrypted) || raw.len() > 128 * 1024 {
        return None;
    }
    let event: Value = serde_json::from_str(raw).ok()?;
    if event["event_id"] != id.as_str()
        || event["type"] != "m.room.message"
        || event.get("room_id").is_some_and(|room| room != &b.room)
        || event["content"]["m.relates_to"]["rel_type"] == "m.thread"
    {
        return None;
    }
    let item = row(&event, &b.owner, &b.peer, &Speakers::default())?;
    Some(preview(&item))
}

pub(super) fn invalidates(event: &Value) -> bool {
    !matches!(
        event["type"].as_str(),
        Some("m.room.message" | "m.reaction")
    ) || event["content"]["m.relates_to"]["rel_type"] == "m.replace"
        || !event["unsigned"]["redacted_because"].is_null()
}

type Scope = (uuid::Uuid, u64);

pub(super) struct Topics {
    scope: Scope,
    started: std::time::Instant,
    pending: Vec<OwnedEventId>,
    rx: Option<watch::Receiver<Value>>,
    task: Option<JoinHandle<()>>,
}

impl Topics {
    pub(super) fn new(items: &Value, scope: Scope, old: Option<Self>) -> Self {
        let mut pending = Vec::new();
        for item in items.as_array().into_iter().flatten().rev() {
            if item["reply"]["missingTopic"] == true
                && let Some(id) = item["thread"].as_str()
                && let Ok(root) = EventId::parse(id)
                && !pending.contains(&root)
            {
                pending.push(root);
                if pending.len() == 4 {
                    break;
                }
            }
        }
        // Keep both resolved questions and work in progress across ordinary
        // replies. An edit, redaction, sync gap or recipient change invalidates
        // the scope. Give failed lookups another chance on a later rebuild.
        if let Some(prev) = old
            && prev.scope == scope
            && prev.pending == pending
            && prev.started.elapsed() < Duration::from_secs(60)
        {
            return prev;
        }
        Self {
            scope,
            started: std::time::Instant::now(),
            pending,
            rx: None,
            task: None,
        }
    }

    pub(super) fn snapshot(&mut self, room: &Room, b: &Binding, offline: bool) -> Value {
        if let Some(rx) = &self.rx {
            return rx.borrow().clone();
        }
        if offline || self.pending.is_empty() || b.peer.is_empty() {
            return Value::Null;
        }
        let ids = self.pending.clone();
        let room = room.clone();
        let b = b.clone();
        let (tx, rx) = watch::channel(json!({}));
        self.rx = Some(rx);
        self.task = Some(tokio::spawn(async move {
            for id in ids {
                let Ok(Ok(event)) =
                    tokio::time::timeout(Duration::from_secs(2), room.event(&id, None)).await
                else {
                    continue;
                };
                if let Some(value) = question(
                    event.raw().json().get(),
                    event.encryption_info().is_some(),
                    &b,
                    &id,
                ) {
                    tx.send_modify(|map| map[id.as_str()] = value);
                }
            }
        }));
        Value::Null
    }
}

impl Drop for Topics {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::mock;
    use super::*;

    #[test]
    fn only_an_authorized_decrypted_question_can_supply_a_topic() {
        let b = mock();
        let id = matrix_sdk::ruma::event_id!("$root");
        let root = json!({
            "type":"m.room.message","room_id":b.room,"event_id":id,"sender":b.owner,
            "origin_server_ts":1,"content":{"msgtype":"m.text","body":"A\n question",
            "formatted_body":"<b>not a topic</b>"}
        });
        let projected = |e: &Value| question(&e.to_string(), true, &b, id);
        assert_eq!(
            projected(&root),
            Some(json!({"text":"A question","sender":b.owner,"mine":true}))
        );
        assert!(question(&root.to_string(), false, &b, id).is_none());
        for (field, value) in [
            ("event_id", json!("$different")),
            ("room_id", json!("!another:example.org")),
            ("sender", json!("@other:example.org")),
            ("type", json!("m.room.encrypted")),
            ("unsigned", json!({"redacted_because":{}})),
        ] {
            let mut bad = root.clone();
            bad[field] = value;
            assert!(projected(&bad).is_none());
        }
        for rel in ["m.thread", "m.replace"] {
            let mut bad = root.clone();
            bad["content"]["m.relates_to"] = json!({"rel_type":rel,"event_id":"$another"});
            assert!(projected(&bad).is_none());
        }
    }

    #[test]
    fn only_the_four_newest_distinct_missing_topics_are_requested() {
        let mut rows = vec![];
        for id in ["$1", "$2", "$3", "$4", "$5", "$5", "invalid"] {
            rows.push(json!({"thread":id, "reply":{"missingTopic":true}}));
        }
        rows.push(json!({"thread":"$shown"}));
        assert_eq!(
            json!(Topics::new(&json!(rows), (mock().key, 0), None).pending),
            json!(["$5", "$4", "$3", "$2"])
        );
    }

    #[test]
    fn a_new_message_reuses_the_topic_but_changes_to_the_scope_discard_it() {
        let rows = json!([{"thread":"$root","reply":{"missingTopic":true}}]);
        let scope = (mock().key, 1);
        let mut view = Topics::new(&rows, scope, None);
        view.rx = Some(watch::channel(json!({"$root":{"text":"Topic"}})).1);
        let next = Topics::new(&rows, scope, Some(view));
        assert!(next.rx.is_some());
        let changed = Topics::new(&rows, (scope.0, 2), Some(next));
        assert!(changed.rx.is_none());
        assert!(!invalidates(&json!({"type":"m.room.message"})));
        assert!(invalidates(&json!({"type":"m.room.redaction"})));
        assert!(invalidates(&json!({"type":"m.room.member"})));
        assert!(invalidates(&json!({"type":"m.room.message",
            "content":{"m.relates_to":{"rel_type":"m.replace"}}})));
    }
}
