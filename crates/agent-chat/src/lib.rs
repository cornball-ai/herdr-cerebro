// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Apply one terminal's read-only ACP notifications without a UI or Matrix account.
use serde_json::{Value, json};

#[cfg(feature = "reader")]
mod agent;
#[cfg(feature = "reader")]
mod compose;
#[cfg(feature = "reader")]
mod setup;
#[cfg(all(feature = "reader", target_os = "linux"))]
mod speech;
#[cfg(all(feature = "reader", unix))]
mod transfer;

#[cfg(feature = "reader")]
pub use compose::verify_pin;

#[cfg(feature = "reader")]
pub fn read_command(
    action: &str,
    mut args: impl Iterator<Item = String>,
) -> cerebro_core::Result<Value> {
    match action {
        "--host-version" => Ok(json!(env!("CARGO_PKG_VERSION"))),
        #[cfg(target_os = "linux")]
        "--speak" => speech::speak(args.next().as_deref()),
        #[cfg(target_os = "linux")]
        "--silence" => speech::stop(args.next().as_deref()),
        "--install-agent" => setup::install(args.next().as_deref().unwrap_or_default()),
        "--thread" => {
            let fields = args.collect::<Vec<_>>();
            match agent::read(&fields) {
                Err(agent::CHANGED) => Ok(json!({"error":agent::CHANGED, "threadChanged":true})),
                Err(agent::MISSING) if fields.first().is_some_and(|name| setup::missing(name)) => {
                    Ok(json!({"error":agent::MISSING,"setup":true}))
                }
                other => other,
            }
        }
        #[cfg(unix)]
        "--compose" => compose::send(args.next().as_deref().ok_or("Missing draft.")),
        "--check-agent" | "--branch" | "--stop" => compose::control(action, args.next().as_deref()),
        _ => cerebro_core::composer(action, args.next().as_deref()),
    }
}

pub mod boundaries;
pub mod journal;
mod stream;
pub use stream::{Notification, notifications};

#[derive(Debug, PartialEq, Eq)]
pub enum TranscriptError {
    InvalidNotification,
    SessionChanged,
}

#[derive(Default)]
pub struct Transcript {
    session: Option<String>,
    serial: u64,
    rows: Vec<Value>,
    ready: bool,
}

impl Transcript {
    pub fn rows(&self) -> &[Value] {
        &self.rows
    }
    pub fn session_id(&self) -> Option<&str> {
        self.session.as_deref().filter(|_| self.ready)
    }
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn accept(&mut self, note: &Notification) -> Result<bool, TranscriptError> {
        let id = note.session.as_str();
        if self.session.get_or_insert_with(|| id.to_owned()) != id {
            return Err(TranscriptError::SessionChanged);
        }
        let u = &note.update;
        let at = u["_meta"]["ai.cornball/timestamp"]
            .as_str()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            // Preserve the journal's floor to whole milliseconds, including before 1970.
            .map_or(0., |t| {
                t.as_nanosecond().div_euclid(1_000_000) as f64 / 1000.
            });
        let mut row = match u["sessionUpdate"].as_str() {
            Some("session_info_update") if u["_meta"]["ai.cornball/ready"] == true => {
                self.ready = true;
                return Ok(true);
            }
            Some(kind @ ("agent_message_chunk" | "user_message_chunk"))
                if u["content"]["type"] == "text" =>
            {
                let role = if kind == "agent_message_chunk" {
                    "assistant"
                } else {
                    "user"
                };
                json!({"role":role,"text":u["content"]["text"].as_str().ok_or(TranscriptError::InvalidNotification)?})
            }
            Some("tool_call") => {
                json!({"role":"tool","text":u["title"].as_str().ok_or(TranscriptError::InvalidNotification)?,
                "tool":{"id":u["toolCallId"].as_str().ok_or(TranscriptError::InvalidNotification)?, "status":u["status"],
                "details":tool_details(u)}})
            }
            Some("tool_call_update") => {
                let call = u["toolCallId"]
                    .as_str()
                    .ok_or(TranscriptError::InvalidNotification)?;
                if let Some(prev) = self.rows.iter_mut().rev().find(|r| r["tool"]["id"] == call)
                    && let Some(status) = u["status"].as_str()
                {
                    prev["tool"]["status"] = status.into();
                    return Ok(true);
                }
                return Ok(false);
            }
            _ => return Ok(false),
        };
        self.serial += 1;
        row["entry_id"] = format!("{id}/{}", self.serial).into();
        row["at"] = at.into();
        self.rows.push(row);
        if self.rows.len() > 600 {
            self.rows.drain(..100);
        }
        Ok(true)
    }
}

fn tool_details(update: &Value) -> Vec<&str> {
    update["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "content" && item["content"]["type"] == "text")
        .filter_map(|item| item["content"]["text"].as_str())
        .filter(|text| !text.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_times_preserve_offsets_and_millisecond_precision() {
        let mut transcript = Transcript::default();
        for (stamp, seconds) in [
            ("1970-01-01T01:00:01.123999+01:00", 1.123),
            ("1969-12-31T23:59:59.999999Z", -0.001),
            ("2026-12-22T12:00:00", 0.0),
            ("invalid", 0.0),
        ] {
            let note = Notification {
                session: "test".into(),
                update: json!({
                    "sessionUpdate": "user_message_chunk",
                    "content": {"type": "text", "text": "hello"},
                    "_meta": {"ai.cornball/timestamp": stamp},
                }),
            };
            assert_eq!(transcript.accept(&note), Ok(true));
            assert_eq!(transcript.rows.last().unwrap()["at"], seconds, "{stamp}");
        }
    }

    #[test]
    fn an_attached_transcript_never_combines_sessions_or_duplicates_tool_results() {
        let mut t = Transcript::default();
        let note = |id: &str, update: Value| Notification {
            session: id.into(),
            update,
        };
        let command = json!({"sessionUpdate":"tool_call","toolCallId":"7","title":"List files"});
        assert_eq!(t.accept(&note("a", command.clone())), Ok(true));
        assert_eq!(
            t.accept(&note("b", command)),
            Err(TranscriptError::SessionChanged)
        );
        let done =
            json!({"sessionUpdate":"tool_call_update","toolCallId":"7","status":"completed"});
        assert_eq!(t.accept(&note("a", done)), Ok(true));
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0]["tool"]["status"], "completed");
        assert!(!t.ready);
    }
}
