// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Read-only snapshots from the existing Rust observer. Its stdin is closed,
//! so it exits after the initial ready notification. No terminal input.
use cerebro_core::{Result, tool_status};
use serde_json::{Value, json};
use std::{
    process::Command,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const CHANGED: &str = "The thread changed. Select the agent again.";
pub(super) const MISSING: &str = "The thread reader is unavailable on the agent machine.";

// Only accept the observer's display fields. Raw arguments, reasoning and
// process output never enter the mod. A completion updates the original call.
fn tool_id(u: &Value) -> Option<&str> {
    u["toolCallId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 512)
}

fn tool_details(u: &Value) -> String {
    u["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "content" && item["content"]["type"] == "text")
        .filter_map(|item| item["content"]["text"].as_str())
        .filter(|s| !s.is_empty())
        .take(2)
        .map(|s| s.chars().take(4120).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(bytes: &[u8], expected: &str) -> Result<Value> {
    let mut rows: Vec<Value> = vec![];
    let mut boundary = false;
    let mut session = String::new();
    let mut ready = false;
    let mut before = Value::Null;
    let mut end = Value::Null;
    let mut completions = Vec::new();
    for line in bytes.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let v: Value = serde_json::from_slice(line).map_err(|_| MISSING)?;
        if v["method"] != "session/update" {
            return Err(CHANGED);
        }
        let id = v["params"]["sessionId"].as_str().ok_or(CHANGED)?;
        if (!session.is_empty() && session != id) || (!expected.is_empty() && expected != id) {
            return Err(CHANGED);
        }
        if session.is_empty() {
            session = id.into();
        }
        let u = &v["params"]["update"];
        if u["sessionUpdate"] == "session_info_update" && u["_meta"]["ai.cornball/ready"] == true {
            ready = true;
            before = u["_meta"]["ai.cornball/before"].clone();
            end = u["_meta"]["ai.cornball/end"].clone();
        }
        let kind = match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => "Agent",
            Some("user_message_chunk") => "You",
            Some("tool_call") => "Tool",
            Some("tool_call_update") => {
                if let (Some(id), Some(status)) = (tool_id(u), tool_status(&u["status"])) {
                    if let Some(call) = rows.iter_mut().rev().find(|row| row["callId"] == id) {
                        call["status"] = status.into();
                    } else if completions.len() < 512 {
                        // Its call may be in the preceding page.
                        completions.push(json!([id, status]));
                    }
                }
                continue;
            }
            _ => {
                // Unknown events (including approval requests) break a run.
                boundary = true;
                continue;
            }
        };
        let Some(text) = u["content"]["text"]
            .as_str()
            .or_else(|| u["title"].as_str())
        else {
            boundary = true;
            continue;
        };
        let mut row = json!({
            "sender": kind,
            "rowId": u["_meta"]["ai.cornball/row"].as_str(),
            "mine": kind == "You",
            "bot": kind == "Agent",
            "clipped": text.chars().nth(4000).is_some(),
            "tool": kind == "Tool",
            "text": text.chars().take(4000).collect::<String>(),
            "time": u["_meta"]["ai.cornball/timestamp"],
        });
        if kind != "Tool" {
            row["point"] = json!(u["_meta"]["ai.cornball/point"].as_str());
        }
        if kind == "Tool" {
            row["callId"] = json!(tool_id(u));
            row["status"] = json!(tool_status(&u["status"]));
            row["details"] = tool_details(u).into();
            row["turn"] = json!(u["turnId"].as_str());
            row["boundary"] = boundary.into();
        }
        boundary = false;
        rows.push(row);
        if rows.len() > 120 && u["_meta"]["ai.cornball/row"].is_null() {
            rows.remove(0);
        }
    }
    if !ready {
        return Err(MISSING);
    }
    Ok(json!({"session":session,"rows":rows,"before":before,"end":end,"completions":completions}))
}

// A historical action must re-read the selected record, even after later
// messages have pushed it out of the newest page.
pub fn through(mut args: Vec<String>, point: Option<&str>) -> Result<Value> {
    if let Some(mark) = point {
        let (end, hash) = mark.split_once('-').ok_or(CHANGED)?;
        if hash.len() != 16 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(CHANGED);
        }
        args.push(end.into());
        return snapshot(&args, Some(mark));
    }
    read(&args)
}

pub fn read(args: &[String]) -> Result<Value> {
    snapshot(args, None)
}

// A legacy observer may ignore --page or reject it. Only accept its latest
// snapshot for a historical action if that exact message is still present.
fn accepts(data: &Value, cursor: &str, point: Option<&str>) -> bool {
    if cursor == "latest" || data["end"] == cursor {
        return true;
    }
    data["end"].is_null()
        && point.is_some_and(|mark| {
            data["rows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["point"] == mark))
        })
}

fn snapshot(args: &[String], point: Option<&str>) -> Result<Value> {
    let cursor = match args {
        [_, _, _, _] => "latest",
        [_, _, _, session, pos]
            if !session.is_empty() && pos.parse::<u64>().is_ok_and(|n| n > 0) =>
        {
            pos.as_str()
        }
        _ => return Err(CHANGED),
    };
    let [machine, provider, source, expected, ..] = args else {
        return Err(CHANGED);
    };
    if !machine.is_empty() && !super::setup::valid(machine) {
        return Err(CHANGED);
    }
    let valid = match provider.as_str() {
        "codex" => Uuid::parse_str(source).is_ok() && source.len() == 36 && expected == source,
        "claude" => source.parse::<u32>().is_ok_and(|p| p > 0),
        _ => false,
    };
    if !valid {
        return Err(CHANGED);
    }
    let exe = std::env::current_exe().map_err(|_| MISSING)?;
    let observer = format!("chat-observer{}", std::env::consts::EXE_SUFFIX);
    let sibling = exe.with_file_name(&observer);
    let mut cmd =
        if machine.is_empty() && cerebro_core::gallery_home().map_err(|_| MISSING)?.is_some() {
            // Stock Herdr does not prepend the package's bin directory to PATH.
            Command::new(super::setup::tools(&exe)?.join(observer))
        } else if machine.is_empty() && (cfg!(windows) || sibling.is_file()) {
            // Never search a project's current directory for the Windows helper.
            Command::new(sibling)
        } else if machine.is_empty() {
            Command::new("chat-observer")
        } else {
            let mut cmd = cerebro_core::terminal::command()?;
            cmd.args(["exec", "--on", machine, "--timeout", "7", "--"]);
            cmd.arg("chat-observer");
            cmd
        };
    cmd.args([provider, source]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let capture =
        |cmd| cerebro_core::process::capture(cmd, 16 * 1024 * 1024, deadline).map_err(|_| MISSING);
    let mut paged = Command::new(cmd.get_program());
    paged.args(cmd.get_args()).args(["--page", cursor]);
    let (mut ok, mut bytes) = capture(paged)?;
    if !ok && (cursor == "latest" || point.is_some()) {
        // Retry only a normal exit from an older observer, within the same budget.
        drop(bytes);
        (ok, bytes) = capture(cmd)?;
    }
    if !ok {
        return Err(MISSING);
    }
    let data = decode(&bytes, expected)?;
    if !accepts(&data, cursor, point) {
        return Err(CHANGED);
    }
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversation_rows_match_the_panel_contract() -> Result<()> {
        let input = br#"{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"user_message_chunk","content":{"text":"Hi"},"_meta":{"ai.cornball/timestamp":"2026-12-17T17:00:00Z"}}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"tool_call","title":"Read","rawOutput":"private"}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"Hello"}}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"session_info_update","_meta":{"ai.cornball/ready":true}}}}"#;
        let data = decode(input, "a")?;
        let rows = &data["rows"];
        assert_eq!(rows[0]["mine"], true);
        assert_eq!(rows[0]["bot"], false);
        assert_eq!(rows[0]["time"], "2026-12-17T17:00:00Z");
        assert_eq!(rows[1]["tool"], true);
        assert_eq!(rows[1]["text"], "Read");
        assert!(!data.to_string().contains("private"));
        assert_eq!(rows[2]["mine"], false);
        assert_eq!(rows[2]["bot"], true);
        assert_eq!(rows[2]["tool"], false);
        assert!(rows[2]["time"].is_null());
        Ok(())
    }
    #[test]
    fn updates_stay_on_their_tool_and_only_safe_details_survive() -> Result<()> {
        let input = br#"{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"tool_call","toolCallId":"r","title":"Run","status":"in_progress","content":[{"type":"content","content":{"type":"text","text":"cargo test"}},{"type":"content","content":{"type":"image","text":"secret"}}]}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"request_permission"}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"tool_call","toolCallId":"s","title":"List","status":"pending"}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"tool_call_update","toolCallId":"r","status":"failed","rawOutput":"secret"}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"tool_call_update","toolCallId":"absent","status":"failed"}}}
{"method":"session/update","params":{"sessionId":"a","update":{"sessionUpdate":"session_info_update","_meta":{"ai.cornball/ready":true}}}}"#;
        let data = decode(input, "a")?;
        let rows = data["rows"].as_array().ok_or(MISSING)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["status"], "failed");
        assert_eq!(rows[0]["details"], "cargo test");
        assert_eq!(rows[1]["status"], "pending");
        assert_eq!(rows[1]["boundary"], true);
        assert_eq!(data["completions"], json!([["absent", "failed"]]));
        assert!(!data.to_string().contains("secret"));
        Ok(())
    }
    #[test]
    fn only_matching_actions_can_fall_back_to_an_unpaged_observer() {
        let row = json!({"rows":[{"point":"100-0123456789abcdef"}]});
        assert!(accepts(&row, "100", Some("100-0123456789abcdef")));
        assert!(!accepts(&row, "100", Some("100-0123456789abcdee")));
        assert!(!accepts(&row, "100", None));
        assert!(!accepts(&json!({"end":"101"}), "100", None));
    }
    #[test]
    fn reject_switched_or_unready_threads() {
        let event=br#"{"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"session_info_update","_meta":{"ai.cornball/ready":true}}}}"#;
        assert!(decode(event, "one").is_ok());
        assert!(decode(event, "two").is_err());
        assert!(decode(b"", "").is_err());
    }
}
