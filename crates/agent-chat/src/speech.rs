// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Only read an explicitly selected agent answer, on its source machine.
//! Keep text off the command line and audio off disk. The desktop gets raw
//! mono samples, never a remote filename, codec choice or player command.
use crate::agent;
use cerebro_core::{
    Result,
    audio::{Channel, run},
    draft,
};
use serde_json::{Value, json};
use std::{
    process::Command,
    time::{Duration, Instant},
};
use uuid::Uuid;

const SPEECH: &str = "Speech unavailable. Check cerebro-speak on the agent machine.";
const PLAYER: &str = "Audio unavailable. Check the desktop's aplay output.";
const CHANGED: &str = "The reply changed. Select Play again.";
const HOST: &str = r#"set -e
encoded=$("$HOME/.local/bin/cerebro-speak")
printf '%s' "$encoded" | base64 --decode"#;

fn words(text: &str) -> String {
    let mut code = None;
    let mut prose = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
            if code == Some(marker) {
                code = None
            } else if code.is_none() {
                code = Some(marker)
            }
            continue;
        }
        if code.is_some() {
            continue;
        }
        let mut rest = line.trim_start_matches(['#', '>', '-', ' ']);
        while let Some((before, link)) = rest.split_once("](") {
            let Some((_, after)) = link.split_once(')') else {
                break;
            };
            prose.push_str(before);
            rest = after;
        }
        prose.push_str(rest);
        prose.push(' ');
    }
    prose
        .replace(['*', '`', '[', ']'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn chunks(mut text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    // The Core API caps stdout at 8 MB. Leave room for slow speech.
    while text.len() > 420 {
        let head = &text[..text.floor_char_boundary(420)];
        let n = head
            .rfind(['.', '?', '!'])
            .filter(|n| *n > 140)
            .map(|n| n + 1)
            .or_else(|| head.rfind(' ').filter(|n| *n > 0))
            .unwrap_or(head.len());
        parts.push(&text[..n]);
        text = text[n..].trim_start();
    }
    if !text.is_empty() {
        parts.push(text)
    }
    parts
}

// Validate the complete WAV before feeding only 24 kHz PCM to the player.
fn samples(wav: &[u8]) -> Result<&[u8]> {
    let length = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    if wav.len() < 44
        || &wav[..4] != b"RIFF"
        || &wav[8..12] != b"WAVE"
        || length(&wav[4..]) != wav.len() - 8
    {
        return Err(SPEECH);
    }
    let mut data = &wav[12..];
    let mut valid = false;
    while data.len() >= 8 {
        let size = length(&data[4..]);
        let part = data.get(8..8 + size).ok_or(SPEECH)?;
        match &data[..4] {
            b"fmt " => {
                valid = part.len() >= 16
                    && part[..4] == [1, 0, 1, 0]
                    && length(&part[4..]) == 24_000
                    && part[12..16] == [2, 0, 16, 0]
            }
            b"data" if valid && size >= 1024 && size.is_multiple_of(2) => return Ok(part),
            _ => (),
        }
        data = data.get(8 + size + size % 2..).ok_or(SPEECH)?;
    }
    Err(SPEECH)
}

pub fn stop(id: Option<&str>) -> Result<Value> {
    let id = Uuid::parse_str(id.ok_or(CHANGED)?).map_err(|_| CHANGED)?;
    Channel::Playback
        .send(id, b'C')
        .map_err(|_| "Speech already ended.")?;
    Ok(json!({"stopped":true}))
}

pub fn speak(id: Option<&str>) -> Result<Value> {
    let id = id.ok_or(CHANGED)?;
    let token = Uuid::parse_str(id).map_err(|_| CHANGED)?;
    let cancel = Channel::Playback.listen(token).map_err(|_| PLAYER)?;
    let body = draft::take_body(id)?;
    let field = |key: &str| body["pin"][key].as_str().map(String::from).ok_or(CHANGED);
    let machine = field("machine")?;
    if machine.is_empty() {
        return Err(CHANGED);
    }
    let result = agent::through(
        vec![
            machine.clone(),
            field("provider")?,
            field("source")?,
            field("session")?,
        ],
        body["point"].as_str(),
    )?;
    let row = result["rows"]
        .as_array()
        .ok_or(CHANGED)?
        .iter()
        .find(|row| {
            row["bot"] == true
                && row["tool"] == false
                && row["text"] == body["text"]
                && row["time"] == body["time"]
                && (body["point"].is_null() || row["point"] == body["point"])
        })
        .ok_or(CHANGED)?;
    let text = words(row["text"].as_str().ok_or(CHANGED)?);
    if text.is_empty() {
        return Err("No spoken text in this reply.");
    }
    let deadline = Instant::now() + Duration::from_secs(560);
    for sentence in chunks(&text) {
        let mut remote = Command::new("hc");
        remote.args([
            "exec",
            "--on",
            &machine,
            "--timeout",
            "130",
            "--stdin",
            "--",
            "/bin/sh",
            "-c",
            HOST,
        ]);
        let wav = run(
            remote,
            sentence.as_bytes(),
            &cancel.socket,
            deadline,
            SPEECH,
        )?;
        let mut player = Command::new("aplay");
        player.args(["-q", "-t", "raw", "-c", "1", "-f", "S16_LE", "-r", "24000"]);
        run(player, samples(&wav)?, &cancel.socket, deadline, PLAYER)?;
    }
    Ok(json!({"played":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoken_markdown_and_multibyte_boundaries() {
        let s =
            words("# Hello **world**\n```sh\nsecret\n```\n[Read](https://example.invalid) `this`.");
        assert_eq!(s, "Hello world Read this.");
        let unicode = "話🍎".repeat(500);
        assert!(chunks(&unicode).iter().all(|p| p.len() <= 420));
        assert_eq!(chunks(&unicode).concat(), unicode);
    }
    #[test]
    fn only_complete_pcm_reaches_the_player() -> Result<()> {
        let mut wav=b"RIFF\x24\x04\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data\0\x04\0\0".to_vec();
        wav.resize(1068, 0);
        assert_eq!(samples(&wav)?.len(), 1024);
        wav[22] = 2;
        assert!(samples(&wav).is_err());
        assert!(samples(&wav[..50]).is_err());
        assert!(stop(Some("not-a-ticket")).is_err());
        Ok(())
    }
}
