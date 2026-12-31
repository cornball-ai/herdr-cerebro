// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use cerebro_core::{Result, draft, files};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    process::Command,
};
use uuid::Uuid;

const TRANSFER: &str = "File transfer failed. Check the agent host.";

struct Transfer(PathBuf);
impl Drop for Transfer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
}

// hc put copies to the terminal's own host. Paste the returned path once
// with the message, never a desktop path or an instruction to run the file.
pub fn transfer(address: &str, selection: &Value) -> Result<String> {
    let (name, data) = files::read(selection)?;
    let dir = draft::runtime()?.join(Uuid::new_v4().to_string());
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|_| TRANSFER)?;
    let copy = Transfer(dir.join(name));
    let mut file = fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&copy.0)
        .map_err(|_| TRANSFER)?;
    file.write_all(&data).map_err(|_| TRANSFER)?;
    drop(file);
    let mut child = Command::new("hc")
        .args(["put", "--json", "--", address])
        .arg(&copy.0)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| TRANSFER)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(150);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(60))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("File transfer timed out. Check the agent before retrying.");
            }
        }
    }
    let result = child.wait_with_output().map_err(|_| TRANSFER)?;
    if !result.status.success() {
        return Err(TRANSFER);
    }
    let saved: Value = serde_json::from_slice(&result.stdout).map_err(|_| TRANSFER)?;
    let path = saved["path"]
        .as_str()
        .filter(|s| s.starts_with('/') && !s.chars().any(char::is_control))
        .ok_or(TRANSFER)?;
    if saved["bytes"] != data.len() {
        return Err(TRANSFER);
    }
    Ok(format!("Attached file: {}", json!(path)))
}
