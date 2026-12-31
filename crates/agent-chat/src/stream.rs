// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Framing for the read-only observer. The first invalid record ends the attachment.
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};

const MAX_FRAME_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
pub struct Notification {
    pub(super) session: String,
    pub(super) update: Value,
}

fn decode(mut frame: Value) -> Option<Notification> {
    if frame["jsonrpc"] != "2.0" || frame["method"] != "session/update" || frame.get("id").is_some()
    {
        return None;
    }
    let params = frame.get_mut("params")?;
    let session = params["sessionId"]
        .as_str()
        .filter(|id| !id.is_empty())?
        .to_owned();
    let update = params.get_mut("update")?.take();
    update["sessionUpdate"].as_str()?;
    Some(Notification { session, update })
}

/// The terminal supplies the expected Codex thread. Claude resolves a PID on the host,
/// so the first valid notification pins that stream to a single session.
pub fn notifications(
    reader: impl Read,
    expected: Option<String>,
) -> impl Iterator<Item = Notification> {
    let mut reader = BufReader::new(reader);
    let mut expected = expected;
    let mut raw = Vec::new();
    std::iter::from_fn(move || {
        raw.clear();
        reader
            .by_ref()
            .take(MAX_FRAME_BYTES)
            .read_until(b'\n', &mut raw)
            .ok()?;
        if raw.last() != Some(&b'\n') {
            return None;
        }
        let note = decode(serde_json::from_slice(&raw).ok()?)?;
        let id = expected.get_or_insert_with(|| note.session.clone());
        (*id == note.session).then_some(note)
    })
    .fuse()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(id: &str) -> String {
        let v = json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":id,"update":{"sessionUpdate":"session_info_update"}
        }});
        format!("{v}\n")
    }

    #[test]
    fn reject_a_wrong_first_thread_and_stop_on_a_midstream_switch() {
        let input = frame("one") + &frame("two") + &frame("one");
        assert_eq!(
            notifications(input.as_bytes(), Some("two".into())).count(),
            0
        );
        let mut stream = notifications(input.as_bytes(), None);
        assert_eq!(stream.next().unwrap().session, "one");
        assert!(stream.next().is_none());
        assert!(stream.next().is_none());
    }

    #[test]
    fn no_partial_frames_rpc_requests_or_malformed_traffic() {
        let valid = frame("one");
        let request = valid.replace("\"params\":", "\"id\":1,\"params\":");
        for bad in [
            valid.trim_end().to_owned(),
            request,
            "garbage\n".into(),
            valid.replace("session/update", "session/prompt"),
            valid.replace("2.0", "1.0"),
            frame(""),
            " ".repeat(MAX_FRAME_BYTES as usize) + &valid,
        ] {
            assert_eq!(notifications(bad.as_bytes(), None).count(), 0);
        }
    }
}
