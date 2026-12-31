// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One private media worker per selected attachment. The mod only gets
//! playback state and short-lived previews created by the reader.
mod sound;
use crate::{IO, Result, app_home, read_json, write};
use cerebro_media as wire;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

const PLAYER: &str = "The media worker stopped. Click to try again.";
const START: &str = "Could not start the player. Check the worker, seccomp and Landlock support.";
const MPV: &str = "Could not load the player. Check libmpv.so.2 (libmpv2 on Ubuntu) and ALSA.";
const DECODE: &str = "Could not decode this attachment.";

// The panel sends thousandths of the track. Use the player's measured
// duration so inaccurate sender metadata cannot move the seek target.
pub fn seek_fraction(action: &str) -> Option<f64> {
    let raw = action.strip_prefix("seek:")?;
    if raw.len() > 4 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = raw.parse::<u16>().ok()?;
    (n <= 1000).then_some(f64::from(n) / 1000.0)
}

// Select a single local decoder from the bytes. A filename or advertised
// MIME type alone must never select a playlist or a network protocol.
fn format_for(bytes: &[u8], video: bool) -> Result<&'static str> {
    if video && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Ok("gif");
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return Ok("mov");
    }
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Ok("matroska");
    }
    if !video {
        if bytes.starts_with(b"ID3") || matches!(bytes, [0xff, b, ..] if b & 0xe0 == 0xe0) {
            return Ok("mp3");
        }
        if bytes.starts_with(b"OggS") {
            return Ok("ogg");
        }
        if bytes.starts_with(b"fLaC") {
            return Ok("flac");
        }
        if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
            return Ok("wav");
        }
    }
    Err("Unsupported recording. Play MP3, M4A, Ogg, WAV, FLAC, MP4 or WebM.")
}

pub struct Player {
    pub id: Uuid,
    last: Instant,
    start: Instant,
    started: bool,
    child: Child,
    opening: Option<JoinHandle<Result<UnixStream>>>,
    socket: Option<UnixStream>,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    video: bool,
    directory: PathBuf,
    frames: std::collections::VecDeque<String>,
    ratio: Option<f64>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        for name in &self.frames {
            let _ = fs::remove_file(self.directory.join(name));
        }
    }
}

fn transfer(mut socket: UnixStream, bytes: Vec<u8>, kind: u8, mode: u8) -> Result<UnixStream> {
    // Never transfer an attachment before the child confirms confinement.
    match wire::read::<4>(&mut socket).map_err(|_| START)? {
        wire::READY => {}
        wire::NO_PLAYER => return Err(MPV),
        _ => return Err(START),
    }
    socket
        .write_all(&(bytes.len() as u64).to_le_bytes())
        .map_err(|_| PLAYER)?;
    socket.write_all(&[kind, mode]).map_err(|_| PLAYER)?;
    socket.write_all(&bytes).map_err(|_| PLAYER)?;
    Ok(socket)
}

impl Player {
    pub fn open(id: Uuid, bytes: Vec<u8>, mode: u8, directory: &Path) -> Result<Self> {
        let launcher: PathBuf = read_json(&app_home()?.join("private-room/launcher.json"))?;
        let root = launcher.parent().filter(|p| p.is_absolute()).ok_or(START)?;
        Self::launch(id, bytes, mode, directory, root)
    }

    fn launch(id: Uuid, bytes: Vec<u8>, mode: u8, directory: &Path, root: &Path) -> Result<Self> {
        let video = mode != wire::AUDIO;
        let format = format_for(&bytes, video)?;
        let kind = wire::FORMATS
            .iter()
            .position(|&f| f == format)
            .ok_or(DECODE)? as u8;
        if bytes.len() as u64 > wire::LIMIT {
            return Err(DECODE);
        }
        let (socket, child_side) = UnixStream::pair().map_err(|_| IO)?;
        let child = wire::worker(root)
            .stdin(Stdio::from(OwnedFd::from(child_side)))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| START)?;
        let mut player = Self {
            id,
            child,
            last: Instant::now(),
            start: Instant::now(),
            started: false,
            opening: None,
            socket: None,
            stop: Arc::default(),
            failed: Arc::default(),
            video,
            directory: directory.to_owned(),
            frames: Default::default(),
            ratio: None,
        };
        let audio = player.child.stdout.take().ok_or(START)?;
        // Never route preview or animation bytes to an audio device,
        // even if a mislabeled attachment contains an audio track.
        if matches!(mode, wire::AUDIO | wire::VIDEO) {
            let failed = player.failed.clone();
            let stop = player.stop.clone();
            std::thread::Builder::new()
                .name("media-output".into())
                .spawn(move || {
                    if sound::play(audio, failed.clone(), stop).is_err() {
                        failed.store(true, Relaxed);
                    }
                })
                .map_err(|_| sound::OUTPUT)?;
        }
        player.opening = Some(tokio::task::spawn_blocking(move || {
            transfer(socket, bytes, kind, mode)
        }));
        Ok(player)
    }

    pub fn expired(&self) -> bool {
        self.last.elapsed() > Duration::from_secs(5)
    }

    // Transfer ownership to the room entry before dropping the worker.
    pub fn take_picture(&mut self) -> Option<(PathBuf, Value)> {
        let file = self.frames.pop_back()?;
        Some((
            self.directory.join(&file),
            json!({"frame":file,"ratio":self.ratio}),
        ))
    }

    pub async fn first_frame(&mut self) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let info = self.poll("poll-media").await?;
                if info["frame"].is_string() {
                    return Ok(());
                }
                if info["ended"] == true {
                    return Err(DECODE);
                }
                tokio::time::sleep(Duration::from_millis(35)).await;
            }
        })
        .await
        .map_err(|_| DECODE)?
    }

    pub async fn poll(&mut self, action: &str) -> Result<Value> {
        self.last = Instant::now();
        if self.failed.load(Relaxed) {
            return Err(sound::OUTPUT);
        }
        if !self.started && self.start.elapsed() > Duration::from_secs(10) {
            return Err(DECODE);
        }
        if let Some(job) = self.opening.take() {
            if !job.is_finished() {
                self.opening = Some(job);
                return Ok(json!({"loading":true}));
            }
            self.socket = Some(job.await.map_err(|_| START)??);
        }
        let request = match action {
            "pause" => wire::PAUSE,
            "seek-back" => wire::BACK,
            "seek-forward" => wire::FORWARD,
            _ => seek_fraction(action).map_or(wire::POLL, |f| (f * 1000.).round() as u16),
        };
        let mut socket = self.socket.take().ok_or(PLAYER)?;
        let video = self.video;
        // Time the entire exchange (including a partial frame), not each
        // successive read. Dropping the player unblocks the pending read.
        let response = tokio::task::spawn_blocking(move || {
            socket
                .write_all(&request.to_le_bytes())
                .map_err(|_| PLAYER)?;
            let status = wire::Status::receive(&mut socket, video).map_err(|_| PLAYER)?;
            Ok::<_, &'static str>((socket, status))
        });
        let (socket, status) = tokio::time::timeout(Duration::from_millis(900), response)
            .await
            .map_err(|_| PLAYER)?
            .map_err(|_| PLAYER)??;
        self.socket = Some(socket);
        if status.flags & wire::LOADING != 0 {
            return Ok(json!({"loading":true}));
        }
        if status.width != 0 {
            self.frame(status.width, status.height, &status.bgra)?;
        }
        if status.flags & wire::ENDED != 0 {
            return Ok(json!({"ended":true, "frame":self.frames.back()}));
        }
        if video && self.frames.is_empty() {
            if self.start.elapsed() > Duration::from_secs(4) {
                return Err(DECODE);
            }
            return Ok(json!({"loading":true}));
        }
        self.started = true;
        Ok(
            json!({"time":status.time,"duration":(status.duration>0.).then_some(status.duration),
            "paused":status.flags & wire::PAUSED != 0,"seekFailed":status.flags & wire::SEEK_FAILED != 0,
            "frame":self.frames.back(),"ratio":self.ratio}),
        )
    }

    fn frame(&mut self, w: u16, h: u16, pixels: &[u8]) -> Result<()> {
        // No paths or compressed images from the untrusted decoder.
        let rgb: Vec<_> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 78)
            .encode(&rgb, w.into(), h.into(), image::ExtendedColorType::Rgb8)
            .map_err(|_| IO)?;
        let name = format!("{}.jpg", Uuid::new_v4());
        write(&self.directory.join(&name), &jpeg, 0o600)?;
        self.frames.push_back(name);
        self.ratio = Some((f64::from(h) / f64::from(w)).clamp(0.15, 2.5));
        if self.frames.len() > 6
            && let Some(old) = self.frames.pop_front()
        {
            let _ = fs::remove_file(self.directory.join(old));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_player_and_unknown_replies_receive_no_attachment() -> std::io::Result<()> {
        for (reply, reason) in [(wire::NO_PLAYER, MPV), (*b"oops", START)] {
            let (client, mut child) = UnixStream::pair()?;
            child.write_all(&reply)?;
            assert_eq!(transfer(client, vec![1], 0, 0).err(), Some(reason));
            assert_eq!(std::io::Read::read(&mut child, &mut [0])?, 0);
        }
        Ok(())
    }

    #[test]
    fn track_positions_are_bounded() {
        assert_eq!(seek_fraction("seek:0"), Some(0.0));
        assert_eq!(seek_fraction("seek:500"), Some(0.5));
        assert_eq!(seek_fraction("seek:1000"), Some(1.0));
        for bad in [
            "seek:1001",
            "seek:-1",
            "seek:",
            "seek:NaN",
            "seek:0.2",
            "seek:+10",
        ] {
            assert_eq!(seek_fraction(bad), None);
        }
    }

    #[test]
    fn restrict_decoders_to_known_recordings() {
        assert_eq!(format_for(b"OggS", false), Ok("ogg"));
        assert_eq!(format_for(b"RIFF0000WAVE", false), Ok("wav"));
        assert_eq!(format_for(b"fLaC", false), Ok("flac"));
        assert_eq!(format_for(b"0000ftyp", true), Ok("mov"));
        assert_eq!(format_for(&[0x1a, 0x45, 0xdf, 0xa3], true), Ok("matroska"));
        assert!(format_for(b"OggS", true).is_err());
        assert!(format_for(b"RIFF0000AVI ", false).is_err());
        assert!(format_for(b"#EXTM3U\nhttps://example.org/a", false).is_err());
    }

    #[test]
    fn mismatched_worker_receives_no_attachment() -> Result<()> {
        use std::io::Read;
        let (a, mut b) = UnixStream::pair().map_err(|_| IO)?;
        b.write_all(b"fail").map_err(|_| IO)?;
        assert_eq!(
            transfer(a, vec![1, 2, 3], 0, wire::AUDIO).err(),
            Some(START)
        );
        assert_eq!(b.read(&mut [0]).map_err(|_| IO)?, 0);
        Ok(())
    }

    // See app/checks/media.sh. The sound output is a private ALSA file.
    #[tokio::test]
    #[ignore = "requires the staged bundle and synthetic clips"]
    async fn play_pause_seek_and_clean_up() -> Result<()> {
        let path = PathBuf::from(std::env::var_os("CEREBRO_TEST_CLIPS").ok_or(IO)?);
        let root = PathBuf::from(std::env::var_os("CEREBRO_TEST_BUNDLE").ok_or(IO)?);
        // Treat an MP4 with a real audio track as a silent animation.
        // The initial frame is stable, even after the decoder exits.
        let clip = fs::read(path.join("av.mp4")).map_err(|_| IO)?;
        let mut poster = Player::launch(Uuid::new_v4(), clip.clone(), wire::STILL, &path, &root)?;
        poster.first_frame().await?;
        let info = poster.poll("poll-media").await?;
        assert_eq!(info["paused"], true);
        assert!(info["time"].as_f64().is_some_and(|s| s < 0.2));
        let (still, _) = poster.take_picture().ok_or(DECODE)?;
        drop(poster);
        assert!(image::image_dimensions(&still).is_ok());
        fs::remove_file(still).map_err(|_| IO)?;
        let mut silent = Player::launch(Uuid::new_v4(), clip, wire::SILENT, &path, &root)?;
        silent.first_frame().await?;
        tokio::time::sleep(Duration::from_millis(180)).await;
        let playing = silent.poll("poll-media").await?;
        assert_eq!(playing["paused"], false);
        assert!(playing["time"].as_f64().is_some_and(|s| s > 0.));
        silent.poll("seek:1000").await?;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(silent.poll("poll-media").await?["ended"], true);
        let (last, _) = silent.take_picture().ok_or(DECODE)?;
        drop(silent);
        assert!(image::image_dimensions(&last).is_ok());
        fs::remove_file(last).map_err(|_| IO)?;
        println!("Silent MP4 still, playback and retained last frame passed");
        // A GIF may request indefinite looping. A single click plays it once.
        let mut bytes = Vec::new();
        {
            use image::codecs::gif::{GifEncoder, Repeat};
            let mut gif = GifEncoder::new(&mut bytes);
            gif.set_repeat(Repeat::Infinite).map_err(|_| IO)?;
            for red in [96, 128, 160] {
                let picture =
                    image::RgbaImage::from_pixel(64, 48, image::Rgba([red, 168, 184, 255]));
                let delay = image::Delay::from_numer_denom_ms(200, 1);
                gif.encode_frame(image::Frame::from_parts(picture, 0, 0, delay))
                    .map_err(|_| IO)?;
            }
        }
        let mut still = Player::launch(Uuid::new_v4(), bytes.clone(), wire::STILL, &path, &root)?;
        still.first_frame().await?;
        assert_eq!(still.poll("poll-media").await?["paused"], true);
        drop(still);
        let mut gif = Player::launch(Uuid::new_v4(), bytes, wire::SILENT, &path, &root)?;
        gif.first_frame().await?;
        let start = Instant::now();
        while gif.poll("poll-media").await?["ended"] != true {
            assert!(start.elapsed() < Duration::from_secs(3), "GIF kept looping");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let (last, _) = gif.take_picture().ok_or(DECODE)?;
        drop(gif);
        let pixel = image::open(&last)
            .map_err(|_| IO)?
            .to_rgb8()
            .get_pixel(8, 8)[0];
        assert!(
            pixel.abs_diff(160) < 8,
            "expected final GIF frame, got {pixel}"
        );
        fs::remove_file(last).map_err(|_| IO)?;
        println!("GIF still, one pass and final frame passed");
        for name in [
            "test.mp3",
            "test.ogg",
            "test.m4a",
            "test.wav",
            "test.flac",
            "test.mp4",
            "test.webm",
            "av.mp4",
            "opus.ogg",
        ] {
            let bytes = fs::read(path.join(name)).map_err(|_| IO)?;
            let video = name.ends_with(".mp4") || name.ends_with(".webm");
            let mode = if video { wire::VIDEO } else { wire::AUDIO };
            let mut player = Player::launch(Uuid::new_v4(), bytes, mode, &path, &root)?;
            let info = loop {
                tokio::time::sleep(Duration::from_millis(90)).await;
                let info = player.poll("poll-media").await?;
                if info["loading"] != true {
                    break info;
                }
            };
            assert!(
                info["duration"].as_f64().is_some_and(|v| v > 13.),
                "{name}: {info}"
            );
            let frame = info["frame"].as_str().map(|file| path.join(file));
            if video {
                assert!(
                    frame
                        .as_ref()
                        .is_some_and(|p| image::image_dimensions(p).is_ok())
                );
            }
            assert_eq!(player.poll("pause").await?["paused"], true);
            for (action, range) in [
                ("seek-forward", 9.5..12.),
                ("seek-back", 0.0..3.),
                ("seek:500", 6.5..7.7),
            ] {
                player.poll(action).await?;
                tokio::time::sleep(Duration::from_millis(160)).await;
                let info = player.poll("poll-media").await?;
                assert_eq!(info["paused"], true);
                assert!(
                    info["time"].as_f64().is_some_and(|v| range.contains(&v)),
                    "{name} {action} {info}"
                );
            }
            assert_eq!(player.poll("pause").await?["paused"], false);
            tokio::time::sleep(Duration::from_millis(300)).await;
            player.poll("poll-media").await?;
            drop(player);
            assert!(frame.is_none_or(|f| !f.exists()));
            println!("{name} passed");
        }
        Ok(())
    }
}
