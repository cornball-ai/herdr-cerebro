// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later
//! Translate complete journal records into the subset of ACP used by attached Chat.
use serde_json::{Value as V, json};

fn message(role: &str, text: &str) -> Option<V> {
    let t = text.trim_start();
    if t.is_empty() {
        return None;
    }
    let kind = match role {
        "assistant" => "agent_message_chunk",
        "user"
            if ![
                "# AGENTS.md instructions for ",
                "<environment_context>",
                "<turn_aborted>",
                "<system-reminder>",
                "<local-command-",
                "<command-name>",
                "<codex_delegation>",
                "<permissions instructions>",
                "<task-notification>",
            ]
            .iter()
            .any(|p| t.starts_with(p)) =>
        {
            "user_message_chunk"
        }
        _ => return None,
    };
    Some(json!({"sessionUpdate":kind,"content":{"type":"text","text":text}}))
}

fn tool(id: &V, name: &V, input: &V) -> Option<V> {
    let id = id.as_str()?;
    let name = name.as_str()?;
    let input = match input.as_str() {
        Some(s) => serde_json::from_str(s).unwrap_or(V::Null),
        None => input.clone(),
    };
    let arg = ["cmd", "command", "file_path", "path"]
        .iter()
        .find_map(|key| input[*key].as_str())
        .unwrap_or("");
    let title: String = if arg.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {}", arg.lines().next().unwrap_or(""))
    }
    .chars()
    .take(150)
    .collect();
    // Keep only display fields. Never pass the entire input, environment or result to Chat.
    let dir = ["workdir", "cwd"]
        .iter()
        .find_map(|key| input[*key].as_str());
    let mut content = Vec::new();
    if let Some(dir) = dir.filter(|d| !d.is_empty()) {
        content.push(detail(&format!("Directory: {dir}")));
    }
    if !arg.is_empty() {
        content.push(detail(arg));
    }
    Some(
        json!({"sessionUpdate":"tool_call","toolCallId":id,"title":title,
        "status":"in_progress","content":content}),
    )
}

fn detail(text: &str) -> V {
    let mut chars = text.chars();
    let mut shown: String = chars.by_ref().take(4096).collect();
    if chars.next().is_some() {
        shown.push_str("\n… [truncated]");
    }
    json!({"type":"content","content":{"type":"text","text":shown}})
}

fn result(id: &V, failed: bool) -> Option<V> {
    Some(
        json!({"sessionUpdate":"tool_call_update","toolCallId":id.as_str()?,
        "status": if failed {"failed"} else {"completed"}}),
    )
}

// Read just the canonical message records. Mirror events, system instructions,
// model reasoning and raw tool outputs never become speech or chat messages.
pub fn updates(row: &V, provider: &str, id: &str) -> Vec<V> {
    let mut out = Vec::new();
    if provider == "codex" {
        if row["type"] != "response_item" {
            return out;
        }
        let p = &row["payload"];
        match p["type"].as_str() {
            Some("message") => {
                let text = p["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|v| matches!(v["type"].as_str(), Some("input_text" | "output_text")))
                    .filter_map(|v| v["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                out.extend(message(p["role"].as_str().unwrap_or(""), &text));
            }
            Some("function_call" | "custom_tool_call") => {
                out.extend(tool(&p["call_id"], &p["name"], &p["arguments"]))
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                let failed = p["output"]
                    .as_str()
                    .and_then(|s| {
                        s.lines().find_map(|line| {
                            line.strip_prefix("Process exited with code ")
                                .or_else(|| line.strip_prefix("Exit code: "))
                        })
                    })
                    .is_some_and(|code| code.trim() != "0");
                out.extend(result(&p["call_id"], failed));
            }
            _ => {}
        }
    } else if provider == "claude"
        && row["sessionId"] == id
        && row["isSidechain"] != true
        && row["isMeta"] != true
        && row["isCompactSummary"] != true
        && row["isVisibleInTranscriptOnly"] != true
    {
        // A prompt submitted during a turn may only exist as a queued attachment.
        // Other attachments include internal task notifications and tool data.
        if row["type"] == "attachment" {
            let a = &row["attachment"];
            if a["type"] == "queued_command"
                && a["commandMode"] == "prompt"
                && a["isMeta"] != true
                && (a.get("origin").is_none() || a["origin"]["kind"] == "human")
                && let Some(text) = a["prompt"].as_str()
                && !text.trim_start().starts_with("[Subagent hand-back]")
            {
                out.extend(message("user", text));
            }
            return out;
        }
        if !matches!(row["type"].as_str(), Some("user" | "assistant")) {
            return out;
        }
        let msg = &row["message"];
        let role = msg["role"].as_str().unwrap_or("");
        if let Some(text) = msg["content"].as_str() {
            out.extend(message(role, text));
        }
        for block in msg["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => out.extend(message(role, block["text"].as_str().unwrap_or(""))),
                Some("tool_use") => out.extend(tool(&block["id"], &block["name"], &block["input"])),
                Some("tool_result") => {
                    out.extend(result(&block["tool_use_id"], block["is_error"] == true))
                }
                _ => {}
            }
        }
    }
    out
}
