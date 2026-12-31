use serde_json::Value;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Block {
    Text(String),
    Card {
        tool: bool,
        title: String,
        status: String,
        details: Vec<String>,
    },
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().filter(|s| !s.trim().is_empty())
}

fn detail(value: &Value) -> String {
    let raw = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| serde_json::to_string_pretty(value).unwrap_or_default());
    let mut chars = raw.chars();
    let mut out: String = chars.by_ref().take(8192).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn card(kind: &str, title: &str, item: &Value, fields: &[(&str, &str)]) -> Option<Block> {
    let details = fields
        .iter()
        .filter_map(|(key, label)| {
            let value = item.get(key).filter(|v| !v.is_null())?;
            Some(format!("{label}\n{}", detail(value)))
        })
        .collect();
    Some(Block::Card {
        tool: matches!(kind, "tool_call" | "tool"),
        title: title.chars().take(240).collect(),
        status: field(item, "status")
            .unwrap_or_default()
            .chars()
            .take(48)
            .collect(),
        details,
    })
}

fn block(item: &Value, run: bool) -> Option<Block> {
    let kind = field(item, if run { "type" } else { "kind" })?;
    let card = |title: &str, item: &Value, fields: &[(&str, &str)]| card(kind, title, item, fields);
    match kind {
        "text" => Some(Block::Text(field(item, "text")?.to_owned())),
        "thinking" | "thought" => card(
            "Thinking",
            item,
            &[("content", "Thought"), ("text", "Thought")],
        ),
        "tool_call" | "tool" => {
            if !run {
                field(item, "tool_call_id")?;
            }
            let title = field(item, "tool_name")
                .or_else(|| field(item, "title"))
                .unwrap_or("Tool call");
            card(
                title,
                item,
                &[
                    ("arguments", "Input"),
                    ("input", "Input"),
                    ("result", "Output"),
                    ("output", "Output"),
                    ("diffs", "Changes"),
                ],
            )
        }
        "plan" => {
            let entries = item.get("entries")?.as_array()?;
            let done = entries
                .iter()
                .filter(|e| field(e, "status") == Some("completed"))
                .count();
            let details = entries
                .iter()
                .take(64)
                .filter_map(|e| {
                    Some(format!(
                        "{} · {}",
                        field(e, "status").unwrap_or("pending"),
                        field(e, "content")?
                    ))
                })
                .collect();
            Some(Block::Card {
                tool: false,
                title: format!("Plan · {done} of {} done", entries.len()),
                status: String::new(),
                details,
            })
        }
        "approval_request" | "confirmation" => {
            let id = if run {
                "confirmation_id"
            } else {
                "approval_id"
            };
            field(item, id)?;
            let title = field(item, "tool_name")
                .or_else(|| field(item, "title"))
                .unwrap_or("Request");
            card(
                &format!("Approval · {title}"),
                item,
                &[
                    (id, "Request"),
                    ("options", "Options"),
                    ("questions", "Questions"),
                    ("parameters", "Parameters"),
                    ("risk_details", "Details"),
                ],
            )
        }
        "approval_response" => card(
            "Approval response",
            item,
            &[("approval_id", "Request"), ("option_id", "Response")],
        ),
        "error" => card(
            field(item, "title")
                .or_else(|| field(item, "message"))
                .unwrap_or("Error"),
            item,
            &[("recovery", "Recovery"), ("details", "Details")],
        ),
        "session_info" => card(
            field(item, "title").unwrap_or("Session"),
            item,
            &[("cwd", "Working directory"), ("commands", "Commands")],
        ),
        "turn_end" => card(
            field(item, "stop_reason").unwrap_or("Turn ended"),
            item,
            &[],
        ),
        _ => None,
    }
}

/// Copy the human-readable answer from a mixed run. An ordinary Matrix message
/// or a card without prose keeps its original fallback.
pub fn mixed_prose(blocks: &[Block]) -> Option<String> {
    if !blocks.iter().any(Block::is_tool) {
        return None;
    }
    let paragraphs: Vec<_> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text(text) if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        })
        .collect();
    (!paragraphs.is_empty()).then(|| paragraphs.join("\n\n"))
}

impl Block {
    pub fn is_tool(&self) -> bool {
        matches!(self, Self::Card { tool: true, .. })
    }
}

/// Evaluate only explicit Matrix metadata. A question or approval can need
/// attention even when its presentation contains a tool block.
pub fn quiet_progress(content: &Value) -> bool {
    if content["ai.cornball.notify"] == false || content["org.agentteams.progress_only"] == true {
        return true;
    }
    if !matches!(field(content, "msgtype"), Some("m.text" | "m.notice"))
        || content.get("org.agentteams.approval").is_some()
        || content.get("org.agentteams.question").is_some()
    {
        return false;
    }
    let mirror = &content["ai.cornball.transcript"];
    if content["msgtype"] == "m.notice"
        && mirror["version"] == 1
        && matches!(field(mirror, "speaker"), Some("user" | "assistant"))
    {
        return true;
    }
    let local = content.get("ai.cornball.agent");
    let local_progress =
        local.is_some_and(|v| matches!(field(v, "kind"), Some("tool" | "thought")));
    if local.is_some() && !local_progress {
        return false;
    }
    let Some(run) = content.get("org.agentteams.run") else {
        return local_progress;
    };
    run["version"] == "1"
        && run["blocks"].as_array().is_some_and(|blocks| {
            !blocks.is_empty()
                && blocks.iter().all(|b| match field(b, "type") {
                    Some("tool_call" | "thinking") => true,
                    Some("text") => b["isStreaming"] == true,
                    _ => false,
                })
        })
}

/// Decode only explicit protocol fields of decrypted text and notice events. An unsupported
/// event keeps its whole Matrix fallback, including when one block in a mixed run is unknown.
pub fn decode(raw: &str, edited: bool) -> Vec<Block> {
    if raw.len() > 512 * 1024
        || !(raw.contains("ai.cornball.agent")
            || raw.contains("org.agentteams.run")
            || raw.contains("\\u"))
    {
        return Vec::new();
    }
    let Some(event) = serde_json::from_str::<Value>(raw).ok() else {
        return Vec::new();
    };
    if field(&event, "type") != Some("m.room.message") {
        return Vec::new();
    }
    let content = &event["content"];
    let content = if edited {
        &content["m.new_content"]
    } else {
        content
    };
    if !matches!(field(content, "msgtype"), Some("m.text" | "m.notice")) {
        return Vec::new();
    }
    decode_content(content)
}

pub(crate) fn decode_content(content: &Value) -> Vec<Block> {
    if let Some(run) = content.get("org.agentteams.run") {
        if field(run, "version") != Some("1") {
            return Vec::new();
        }
        let Some(blocks) = run["blocks"].as_array() else {
            return Vec::new();
        };
        let Some(mut decoded) = blocks
            .iter()
            .map(|b| block(b, true))
            .collect::<Option<Vec<_>>>()
        else {
            return Vec::new();
        };
        if content["ai.cornball.transcript"].is_object() {
            decoded
                .retain(|b| !matches!(b, Block::Text(t) if t == "Additional tool calls omitted."));
        }
        return decoded;
    }
    let local = &content["ai.cornball.agent"];
    if local.get("v").is_some_and(|v| v.as_u64() != Some(1)) {
        return Vec::new();
    }
    block(local, false).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn event(c: Value) -> String {
        json!({"type":"m.room.message","content":c}).to_string()
    }
    #[test]
    fn herdr_mixed_tool_and_prose_preserve_wire_order() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../app/src/herdr_sample.json")).unwrap();
        let blocks = decode(&fixture["event"].to_string(), false);
        assert!(
            matches!(&blocks[..],[Block::Card { title, details, .. },Block::Text(_)] if
            title == "Read settings" && details[0].contains("preferences.json"))
        );
    }
    #[test]
    fn herdr_plain_human_messages_and_unknown_runs_use_matrix_renderer() {
        for c in [
            json!({"msgtype":"m.text","body":"Tool call: rm"}),
            json!({"msgtype":"m.text","org.agentteams.run":{"version":"2","blocks":[]}}),
            json!({"msgtype":"m.text","org.agentteams.run":{"version":"1","blocks":[
                {"type":"text","text":"part"},{"type":"unknown"}]}}),
        ] {
            assert!(decode(&event(c), false).is_empty());
        }
    }
    #[test]
    fn herdr_edit_uses_replacement_and_unknown_edits_remove_stale_cards() {
        let content = json!({"msgtype":"m.notice","ai.cornball.agent":{"v":1,"kind":"plan",
            "entries":[{"content":"Test","status":"completed"}]}});
        let raw = event(json!({"m.new_content":content}));
        assert!(
            matches!(decode(&raw,true).as_slice(),[Block::Card{title,..}] if title=="Plan · 1 of 1 done")
        );
        assert!(decode(&event(content), true).is_empty());
    }

    #[test]
    fn long_mixed_run_copies_only_the_answer_and_preserves_tool_details() {
        let mut blocks: Vec<_> = (0..150).map(|i| json!({
            "type":"tool_call","tool_name":"Run command","arguments":{"command":format!("echo {i}")}
        })).collect();
        blocks.extend([
            json!({"type":"text","text":"First paragraph."}),
            json!({"type":"text","text":"Additional tool calls omitted."}),
            json!({"type":"text","text":"Second paragraph."}),
        ]);
        let decoded = decode_content(&json!({"ai.cornball.transcript":{"version":1},
            "org.agentteams.run":{"version":"1","blocks":blocks}}));
        assert_eq!(decoded.iter().filter(|b| b.is_tool()).count(), 150);
        assert!(
            matches!(&decoded[149], Block::Card { details, .. } if details[0].contains("echo 149"))
        );
        assert_eq!(
            mixed_prose(&decoded).as_deref(),
            Some("First paragraph.\n\nSecond paragraph.")
        );
        assert_eq!(mixed_prose(&[Block::Text("15 tool calls".into())]), None);
    }

    #[test]
    fn notifications_distinguish_work_in_progress_from_answers_and_questions() {
        let mixed = |blocks| json!({"msgtype":"m.text","org.agentteams.run":{"version":"1","blocks":blocks}});
        let tool = json!({"type":"tool_call","tool_name":"List files"});
        let progress = mixed(vec![
            tool.clone(),
            json!({"type":"text","isStreaming":true,"text":"Checking"}),
        ]);
        assert!(quiet_progress(&progress));
        assert!(!quiet_progress(&mixed(vec![
            tool,
            json!({"type":"text","text":"Done."})
        ])));
        let mut question = progress;
        question["org.agentteams.question"] = json!({"id":"q"});
        assert!(!quiet_progress(&question));
        assert!(quiet_progress(
            &json!({"msgtype":"m.text","org.agentteams.progress_only":true})
        ));
        assert!(quiet_progress(
            &json!({"msgtype":"m.notice","ai.cornball.transcript":{"version":1,"speaker":"assistant"}})
        ));
        assert!(!quiet_progress(
            &json!({"msgtype":"m.notice","body":"A person mentioned a tool."})
        ));
    }
}
