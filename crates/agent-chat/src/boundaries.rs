// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Identify one local agent journal and pin a visible message to its byte boundary.
use anyhow::{Context, Result, ensure};
use serde_json::Value as V;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

pub const RECORD: u64 = 2 * 1024 * 1024;

/// Prefer the agent's own configuration. On Windows the profile can exist
/// without a HOME variable. Never fall back to the current directory.
pub fn agent_home(provider: &str) -> Result<PathBuf> {
    let (key, default) = match provider {
        "codex" => ("CODEX_HOME", ".codex"),
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude"),
        _ => anyhow::bail!("Unsupported agent"),
    };
    let root = std::env::var_os(key)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(default)))
        .context("Missing agent home")?;
    ensure!(root.is_absolute(), "Expected an absolute agent home");
    Ok(root)
}

pub fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub fn claude_path(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(uuid(id), "invalid session");
    let mut hits = vec![];
    for dir in fs::read_dir(root.join("projects"))? {
        let dir = dir?;
        if !dir.file_type()?.is_dir() {
            continue;
        }
        let path = dir.path().join(format!("{id}.jsonl"));
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            hits.push(path);
        }
    }
    ensure!(hits.len() == 1, "no unique Claude transcript");
    Ok(hits.remove(0))
}

fn locate(dir: &Path, depth: usize, suffix: &str, hits: &mut Vec<PathBuf>) -> Result<()> {
    for item in fs::read_dir(dir)? {
        let entry = item?;
        let t = entry.file_type()?;
        let name = entry.file_name();
        let n = name.to_string_lossy();
        if depth > 0 && t.is_dir() && n.bytes().all(|c| c.is_ascii_digit()) {
            locate(&entry.path(), depth - 1, suffix, hits)?;
        } else if t.is_file() && n.starts_with("rollout-") && n.ends_with(suffix) {
            hits.push(entry.path());
        }
    }
    Ok(())
}

pub fn codex_path(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(uuid(id), "invalid thread");
    let mut hits = vec![];
    locate(
        &root.join("sessions"),
        3,
        &format!("-{id}.jsonl"),
        &mut hits,
    )?;
    ensure!(hits.len() == 1, "no unique Codex transcript");
    let path = hits.remove(0);
    let mut header = String::new();
    BufReader::new(fs::File::open(&path)?.take(RECORD)).read_line(&mut header)?;
    let v: V = serde_json::from_str(&header)?;
    ensure!(
        v["type"] == "session_meta" && v["payload"]["id"] == id,
        "thread mismatch"
    );
    Ok(path)
}

// Detect replaced or truncated records. Never pass prompt text to the command line.
pub fn point(end: u64, record: &[u8]) -> String {
    // FNV-1a is a stable record checksum across host toolchains. It detects
    // accidental journal changes. Session identity is verified separately.
    let checksum = record.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{end}-{checksum:016x}")
}

#[test]
fn record_marks_are_stable_across_builds() {
    assert_eq!(point(6, b"hello"), "6-a430d84680aabd0b");
    assert_ne!(point(6, b"hello"), point(6, b"jello"));
}
