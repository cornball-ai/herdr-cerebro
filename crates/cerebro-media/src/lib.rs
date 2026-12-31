// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The only code shared by the Matrix reader and the media process.
//! Playback uses a private duplex socket and a separate 48 kHz S16LE stereo pipe.
//! Never accept a string, file name or allocation size from the decoder.
#![forbid(unsafe_code)]

use std::io::{self, ErrorKind::InvalidData, Read, Write};

/// Use the system loader's defaults. Never pass library paths, display,
/// D-Bus, sound server, proxy, home or session variables through.
pub fn worker(root: &std::path::Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(root.join("cerebro-media"));
    cmd.current_dir("/")
        .env_clear()
        .env("ALSA_CONFIG_PATH", root.join("alsa.conf"))
        .env("OPENBLAS_NUM_THREADS", "1")
        .env("MALLOC_ARENA_MAX", "2");
    cmd
}

pub const READY: [u8; 4] = *b"CBM2";
pub const NO_PLAYER: [u8; 4] = *b"NOPL";
pub const FORMATS: [&str; 7] = ["mp3", "flac", "mov", "ogg", "matroska", "wav", "gif"];
pub const AUDIO: u8 = 0;
pub const VIDEO: u8 = 1;
pub const STILL: u8 = 2;
pub const SILENT: u8 = 3;
pub const LIMIT: u64 = 64 * 1024 * 1024;
pub const WIDTH: u16 = 640;
pub const HEIGHT: u16 = 480;
pub const POLL: u16 = 1001;
pub const PAUSE: u16 = 1002;
pub const BACK: u16 = 1003;
pub const FORWARD: u16 = 1004;
// 0..=1000 seeks to a fraction of the measured track.
pub const LOADING: u8 = 1;
pub const PAUSED: u8 = 2;
pub const ENDED: u8 = 4;
pub const SEEK_FAILED: u8 = 8;

#[derive(Default, Debug)]
pub struct Status {
    pub flags: u8,
    pub time: f64,
    pub duration: f64,
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

impl Status {
    pub fn send(&self, mut out: impl Write) -> io::Result<()> {
        out.write_all(&[self.flags])?;
        out.write_all(&self.time.to_le_bytes())?;
        out.write_all(&self.duration.to_le_bytes())?;
        out.write_all(&self.width.to_le_bytes())?;
        out.write_all(&self.height.to_le_bytes())?;
        out.write_all(&self.bgra)
    }

    pub fn receive(mut input: impl Read, video: bool) -> io::Result<Self> {
        let flags = read::<1>(&mut input)?[0];
        let time = f64::from_le_bytes(read(&mut input)?);
        let duration = f64::from_le_bytes(read(&mut input)?);
        let width = u16::from_le_bytes(read(&mut input)?);
        let height = u16::from_le_bytes(read(&mut input)?);
        if flags & !(LOADING | PAUSED | ENDED | SEEK_FAILED) != 0
            || ![time, duration]
                .iter()
                .all(|v| (0.0..=31_536_000.).contains(v))
            || width > WIDTH
            || height > HEIGHT
            || (width == 0) != (height == 0)
            || (!video && width != 0)
        {
            return Err(InvalidData.into());
        }
        let mut bgra = vec![0; usize::from(width) * usize::from(height) * 4];
        input.read_exact(&mut bgra)?;
        Ok(Self {
            flags,
            time,
            duration,
            width,
            height,
            bgra,
        })
    }
}

pub fn read<const N: usize>(mut input: impl Read) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    input.read_exact(&mut data)?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_headers_before_allocating() -> io::Result<()> {
        for status in [
            Status {
                flags: 255,
                ..Status::default()
            },
            Status {
                duration: f64::NAN,
                ..Status::default()
            },
            Status {
                time: -1.,
                ..Status::default()
            },
            Status {
                width: WIDTH + 1,
                height: 2,
                ..Status::default()
            },
            Status {
                width: 1,
                height: u16::MAX,
                ..Status::default()
            },
            Status {
                width: 1,
                height: 0,
                ..Status::default()
            },
        ] {
            let mut data = Vec::new();
            status.send(&mut data)?;
            assert_eq!(
                Status::receive(&data[..], true).err().map(|e| e.kind()),
                Some(InvalidData)
            );
        }
        Ok(())
    }

    #[test]
    fn only_complete_video_frames_cross_the_boundary() -> io::Result<()> {
        let mut data = Vec::new();
        let status = Status {
            width: 1,
            height: 1,
            bgra: vec![1, 2, 3, 4],
            ..Status::default()
        };
        status.send(&mut data)?;
        assert!(Status::receive(&data[..], false).is_err());
        assert_eq!(Status::receive(&data[..], true)?.bgra, status.bgra);
        data.pop();
        assert!(Status::receive(&data[..], true).is_err());
        Ok(())
    }
}
