// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One backwards page. Offsets are exclusive ends of complete JSONL records.
//! A growing journal never changes an earlier page or its branch points.
use super::{RECORD, TAIL, point, updates, write_update};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom, Write};

const ROWS: usize = 120;

// A tool can write a single record larger than the entire page budget.
// Find the previous boundary without allocating the record or returning a
// cursor in the middle of a line. A partial final record is never displayed.
fn boundary(file: &mut (impl Read + Seek), mut end: u64) -> Result<u64> {
    let mut block = [0; 32 * 1024];
    while end > 0 {
        let n = end.min(block.len() as u64) as usize;
        end -= n as u64;
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut block[..n])?;
        if let Some(i) = block[..n].iter().rposition(|b| *b == b'\n') {
            return Ok(end + i as u64 + 1);
        }
    }
    Ok(0)
}

pub(super) fn snapshot(
    mut file: impl Read + Seek,
    provider: &str,
    session: &str,
    cursor: &str,
    out: &mut impl Write,
) -> Result<()> {
    let len = file.seek(SeekFrom::End(0))?;
    let end = if cursor == "latest" {
        boundary(&mut file, len)?
    } else {
        cursor.parse::<u64>()?
    };
    ensure!(end <= len, "journal truncated");
    let start = end.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    (&mut file).take(end - start).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == end - start);
    ensure!(
        end == 0 || bytes.last() == Some(&b'\n'),
        "invalid journal position"
    );
    let mut pos = bytes.len();
    let mut rows = 0;
    let mut records = Vec::new();
    while pos > 0 && rows < ROWS && records.len() < ROWS * 4 {
        let first = bytes[..pos - 1]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        if first == 0 && start > 0 {
            break;
        }
        let line = &bytes[first..pos - 1];
        let offset = start + pos as u64;
        pos = first;
        if line.len() > RECORD as usize {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let mut events = updates(&record, provider, session);
        if events.is_empty() {
            continue;
        }
        for (index, event) in events.iter_mut().enumerate() {
            let mut meta = json!({"ai.cornball/timestamp":record["timestamp"],
                "ai.cornball/row":format!("{offset}:{index}")});
            if event["sessionUpdate"] != "tool_call_update" {
                rows += 1;
            }
            if matches!(
                event["sessionUpdate"].as_str(),
                Some("user_message_chunk" | "agent_message_chunk")
            ) {
                meta["ai.cornball/point"] = point(offset, line).into();
                // Keep one extra character for the desktop's excerpt indicator.
                if let Some(text) = event["content"]["text"].as_str() {
                    event["content"]["text"] = text.chars().take(4001).collect::<String>().into();
                }
            }
            event["_meta"] = meta;
        }
        records.push(events);
    }
    let before = if start > 0 && pos == bytes.len() {
        boundary(&mut file, start)?
    } else {
        start + pos as u64
    };
    ensure!(before == 0 || before < end, "no complete journal records");
    for event in records.into_iter().rev().flatten() {
        write_update(out, session, event)?;
    }
    write_update(
        out,
        session,
        json!({"sessionUpdate":"session_info_update",
        "_meta":{"ai.cornball/ready":true,
        "ai.cornball/end":end.to_string(),
        "ai.cornball/before":(before>0).then(||before.to_string())}}),
    )?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn read(input: &[u8], cursor: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        snapshot(Cursor::new(input), "claude", "session", cursor, &mut out)?;
        Ok(out
            .split(|c| *c == b'\n')
            .filter(|b| !b.is_empty())
            .map(serde_json::from_slice::<Value>)
            .collect::<serde_json::Result<Vec<_>>>()?
            .into_iter()
            .map(|row| row["params"]["update"].clone())
            .collect())
    }

    #[test]
    fn oversized_records_do_not_hide_older_messages() -> Result<()> {
        let mut bytes=b"{\"type\":\"assistant\",\"sessionId\":\"session\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Start\"}]}}\n".to_vec();
        let end = bytes.len().to_string();
        bytes.resize(TAIL as usize + 1024, b' ');
        assert_eq!(read(&bytes, "latest")?[0]["content"]["text"], "Start");
        bytes.push(b'\n');
        let page = read(&bytes, "latest")?;
        assert_eq!(page[0]["_meta"]["ai.cornball/before"], end);
        assert_eq!(read(&bytes, &end)?[0]["content"]["text"], "Start");
        Ok(())
    }

    #[test]
    fn walk_past_120_rows_while_new_records_arrive() -> Result<()> {
        let mut input = Vec::new();
        for i in 0..247 {
            writeln!(
                input,
                "{}",
                json!({"sessionId":"session","type":"assistant",
                "message":{"role":"assistant","content":[{"type":"text","text":format!("message {i}")}]}})
            )?;
        }
        input.extend_from_slice(b"{\"incomplete\":");
        let live = read(&input, "latest")?;
        assert_eq!(live.len(), ROWS + 1);
        assert_eq!(live[0]["content"]["text"], "message 127");
        let meta = &live[ROWS]["_meta"];
        input.extend_from_slice(b"true}\n");
        assert_eq!(
            read(&input, meta["ai.cornball/end"].as_str().unwrap())?,
            live
        );
        let previous = read(&input, meta["ai.cornball/before"].as_str().unwrap())?;
        assert_eq!(previous[119]["content"]["text"], "message 126");
        let old = read(
            &input,
            previous[120]["_meta"]["ai.cornball/before"]
                .as_str()
                .unwrap(),
        )?;
        assert_eq!(old[0]["content"]["text"], "message 0");
        assert!(old[7]["_meta"]["ai.cornball/before"].is_null());
        let mark = old[0]["_meta"]["ai.cornball/point"].as_str().unwrap();
        assert_eq!(read(&input, mark.split_once('-').unwrap().0)?[0], old[0]);
        assert!(read(&input, "2").is_err());
        assert!(read(&input, "99999999").is_err());
        Ok(())
    }
}
