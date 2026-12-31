// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Desktop dictation. Only an explicit finish releases PCM to the configured
//! SSH host. A lost panel, closed window or elapsed limit cancels the take.
use crate::{Result, audio};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    os::unix::{fs::OpenOptionsExt, net::UnixDatagram},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MIC: &str = "Could not record. Check arecord and the desktop microphone.";
const HOST: &str = "Check the dictation host and the private Whisper service.";
const CANCEL: &str = "Recording cancelled.";
const LIMIT: usize = 32000 * 60;

fn wav(pcm: &[u8]) -> Result<Vec<u8>> {
    if pcm.len() < 6400 || pcm.len() > LIMIT || !pcm.len().is_multiple_of(2) {
        return Err("Record between a moment and one minute.");
    }
    let size = pcm.len() as u32;
    let mut data = Vec::with_capacity(44 + pcm.len());
    data.extend(b"RIFF");
    data.extend((size + 36).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    for v in [1u16, 1] {
        data.extend(v.to_le_bytes());
    }
    for v in [16000u32, 32000] {
        data.extend(v.to_le_bytes());
    }
    for v in [2u16, 16] {
        data.extend(v.to_le_bytes());
    }
    data.extend(b"data");
    data.extend(size.to_le_bytes());
    data.extend(pcm);
    Ok(data)
}

// Dictation and calls run in separate processes on the same desktop.
pub fn microphone() -> Result<fs::File> {
    microphone_lock(&crate::draft::runtime()?.join("microphone.lock"))
}

fn microphone_lock(path: &std::path::Path) -> Result<fs::File> {
    if path.is_symlink() {
        return Err(MIC);
    }
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|_| MIC)?;
    lock.try_lock()
        .map_err(|_| "The microphone is already in use.")?;
    Ok(lock)
}

#[test]
fn lock_is_exclusive_and_releases_on_close() -> Result<()> {
    let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let guard = microphone_lock(&path)?;
    assert!(microphone_lock(&path).is_err());
    drop(guard);
    // Parallel process tests can inherit the open description briefly
    // between fork and exec. Still require release within one second.
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match microphone_lock(&path) {
            Ok(_) => break,
            Err(e) if Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    fs::remove_file(path).map_err(|_| MIC)
}

fn record(control: &UnixDatagram) -> Result<Vec<u8>> {
    let _lock = microphone()?;
    let mut child = Command::new("arecord")
        .args([
            "-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", "16000", "-d", "60",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| MIC)?;
    let input = child.stdout.take().ok_or(MIC)?;
    let reader = thread::spawn(move || {
        let mut pcm = Vec::new();
        input
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut pcm)
            .map_err(|_| MIC)?;
        Ok::<_, &'static str>(pcm)
    });
    let start = Instant::now();
    let mut alive = start;
    let result = loop {
        let mut cmd = [0];
        if control.recv(&mut cmd).is_ok() {
            match cmd[0] {
                b'F' => break Ok(()),
                b'P' => alive = Instant::now(),
                _ => break Err(CANCEL),
            }
        }
        if alive.elapsed() > Duration::from_secs(4) || start.elapsed() > Duration::from_secs(61) {
            break Err(CANCEL);
        }
        match child.try_wait() {
            Ok(None) => thread::sleep(Duration::from_millis(35)),
            Ok(Some(exit)) if exit.success() => {
                break Err("Recording limit reached. Try a shorter message.");
            }
            _ => break Err(MIC),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let pcm = reader.join().map_err(|_| MIC)??;
    result?;
    wav(&pcm)
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 120
        && !host.starts_with('-')
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
pub fn action(action: &str, id: Option<&str>) -> Result<Value> {
    let id = Uuid::parse_str(id.ok_or(MIC)?).map_err(|_| MIC)?;
    if action != "--dictate" {
        let op = match action {
            "--mic-finish" => b'F',
            "--mic-pulse" => b'P',
            _ => b'C',
        };
        audio::Channel::Dictation.send(id, op).map_err(|_| CANCEL)?;
        return Ok(json!({"ok":true}));
    }
    // The desktop launcher already records its path. Read the current alias
    // there on every take, without copying or caching a recipient.
    let exe = std::env::current_exe().map_err(|_| HOST)?;
    let launcher = exe.with_file_name("launcher.json");
    let origin = if launcher.try_exists().map_err(|_| HOST)? {
        serde_json::from_slice::<std::path::PathBuf>(&fs::read(launcher).map_err(|_| HOST)?)
            .map_err(|_| HOST)?
    } else {
        exe
    };
    let host = fs::read_to_string(origin.with_file_name("speech-host"))
        .map_err(|_| "Configure speech-host beside the launcher or reader before dictating.")?;
    let machine = host.trim();
    if !valid_host(machine) {
        return Err(HOST);
    }
    let control = audio::Channel::Dictation.listen(id).map_err(|_| MIC)?;
    let audio = record(&control.socket)?;
    let mut remote = Command::new("hc");
    remote.args([
        "exec",
        "--on",
        machine,
        "--timeout",
        "115",
        "--stdin",
        "--",
        "/bin/sh",
        "-c",
        r#"exec "$HOME/.local/bin/cerebro-transcribe""#,
    ]);
    let data = audio::run(
        remote,
        &audio,
        &control.socket,
        Instant::now() + Duration::from_secs(120),
        HOST,
    )?;
    let output: Value = serde_json::from_slice(&data).map_err(|_| HOST)?;
    let text = output["text"]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && s.len() <= 16_384 && !s.chars().any(|c| c.is_control() && c != '\n')
        })
        .ok_or("No speech recognized.")?;
    Ok(json!({"text":text}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mono_capture_is_bounded_and_has_correct_header() -> Result<()> {
        assert!(wav(&[]).is_err());
        assert!(wav(&vec![0; LIMIT + 2]).is_err());
        let bytes = wav(&[1; 8000])?;
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[24..28], &16000u32.to_le_bytes());
        assert_eq!(&bytes[40..44], &8000u32.to_le_bytes());
        assert_eq!(bytes.len(), 8044);
        assert!(valid_host("agent-1"));
        assert!(!valid_host("-o"));
        assert!(!valid_host("remote; other"));
        Ok(())
    }
}
