// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Presentation hints only. These never affect membership, trust or sending.
//! A transcript relay can post both halves of a conversation.
use matrix_sdk::{Room, ruma::events::StateEventType};
use serde_json::Value;
use std::collections::HashSet;

const TRANSCRIPT: &str = "ai.cornball.transcript";

#[derive(Default)]
pub struct Speakers {
    relay: Option<String>,
    bots: HashSet<String>,
}

fn marker(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

impl Speakers {
    pub async fn in_room(room: &Room, encrypted: bool, peer: &str) -> Self {
        let mut speakers = Self::default();
        // Read the SDK's local state cache once per page, never once per bubble.
        if let Ok(Some(event)) = room.get_state_event(StateEventType::RoomCreate, "").await
            && let Ok(create) = serde_json::to_value(event)
        {
            speakers.creator(&create, encrypted, peer);
        }
        for kind in ["org.matrix.msc4332.commands", "m.bot.commands"] {
            if let Ok(events) = room.get_state_events(kind.into()).await {
                for event in events {
                    if let Ok(state) = serde_json::to_value(event) {
                        speakers.commands(&state);
                    }
                }
            }
        }
        speakers
    }

    fn creator(&mut self, create: &Value, encrypted: bool, peer: &str) {
        let Some(id) = create["sender"].as_str() else {
            return;
        };
        let content = &create["content"];
        let remote = &content["ai.cornball.corteza.remote"];
        if marker(&content[TRANSCRIPT]) {
            self.relay = Some(id.to_owned());
        } else if encrypted
            && id == peer
            && (marker(&content["dev.codex.mirror"])
                || (remote["owner"] == id && remote["session_id"].is_string()))
        {
            self.bots.insert(id.to_owned());
        }
    }

    fn commands(&mut self, state: &Value) {
        if let Some(sender) = state["sender"].as_str()
            && state["state_key"] == sender
            && state["content"]["commands"]
                .as_array()
                .is_some_and(|entries| {
                    entries.iter().any(|entry| {
                        entry["syntax"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty())
                    })
                })
        {
            self.bots.insert(sender.to_owned());
        }
    }

    pub fn is_source_bot(&self, sender: &str) -> bool {
        self.relay.as_deref() == Some(sender) || self.bots.contains(sender)
    }

    pub fn bot(&self, sender: &str, owner: &str, content: &Value) -> bool {
        if sender == owner {
            return false;
        }
        if self.relay.as_deref() == Some(sender) {
            let turn = &content[TRANSCRIPT];
            return turn["version"] == 1 && turn["speaker"] == "assistant";
        }
        self.bots.contains(sender)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transcript_speaker_belongs_only_to_the_relay() {
        let mut s = Speakers::default();
        let create = json!({"sender":"relay","content":{(TRANSCRIPT):"a".repeat(64)}});
        let turn = |who: &str| json!({(TRANSCRIPT):{"version":1,"speaker":who}});
        s.creator(&create, true, "relay");
        assert!(s.bot("relay", "me", &turn("assistant")));
        for speaker in ["user", "relay", ""] {
            assert!(!s.bot("relay", "me", &turn(speaker)));
        }
        assert!(!s.bot("other", "me", &turn("assistant")));
        assert!(!s.bot("relay", "relay", &turn("assistant")));
        assert!(!s.bot("relay", "me", &Value::Null));
    }

    #[test]
    fn declarations_are_self_scoped() {
        let mut s = Speakers::default();
        let commands = |who: &str| {
            json!({"sender":"agent","state_key":who,
            "content":{"commands":[{"syntax":"ask"}]}})
        };
        s.commands(&commands("person"));
        assert!(!s.bot("person", "me", &Value::Null));
        assert!(!s.bot("agent", "me", &Value::Null));
        s.commands(&commands("agent"));
        assert!(s.bot("agent", "me", &Value::Null));
        assert!(!s.bot("agent", "agent", &Value::Null));
    }
}
