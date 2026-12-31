// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One selected Matrix attachment per process. The caller kills and reaps
//! the process on stop, expiry, timeout, EOF or protocol error.
#![deny(unsafe_code)]

#[allow(unsafe_code)]
mod linux;
#[allow(unsafe_code)]
mod mpv;

use cerebro_media::*;
use std::{
    ffi::CString,
    io::{self, Error, Read, Seek, Write},
    os::fd::AsRawFd,
};

fn main() -> io::Result<()> {
    linux::prepare()?;
    let api = mpv::Api::load();
    let (mut control, mut file) = linux::confine()?;
    let api = api.inspect_err(|_| {
        let _ = control.write_all(&NO_PLAYER);
    })?;
    if std::env::args().nth(1).as_deref() == Some("--probe") {
        return probe();
    }
    linux::limit_audio_pipe()?;
    control.write_all(&READY)?;
    let len = u64::from_le_bytes(read(&mut control)?);
    let [format, mode] = read(&mut control)?;
    let format = FORMATS
        .get(usize::from(format))
        .ok_or(Error::other("format"))?;
    if !matches!(mode, AUDIO | VIDEO | STILL | SILENT) {
        return Err(Error::other("playback mode"));
    }
    let video = mode != AUDIO;
    if !(1..=LIMIT).contains(&len) || io::copy(&mut (&control).take(len), &mut file)? != len {
        return Err(Error::other("input size"));
    }
    file.rewind()?;
    linux::seal(file.as_raw_fd())?;
    let player = mpv::Player::start(&api, file.as_raw_fd(), format, mode)?;
    let mut refresh = video;
    loop {
        let action = u16::from_le_bytes(read(&mut control)?);
        let mut status = Status::default();
        if player.flag(c"idle-active") {
            return Err(Error::other("recording unavailable"));
        } else if player.flag(c"eof-reached") {
            // A whole frame (or a short clip) can fit between UI polls.
            // keep-open leaves the last picture available at EOF.
            if mode == SILENT {
                player.screenshot(&mut status);
            }
            status.flags |= ENDED;
        } else if let Some(now) = player.number(c"time-pos") {
            if action == PAUSE {
                player.command(&[c"cycle", c"pause"])?;
            }
            let paused = player.flag(c"pause");
            if paused {
                status.flags |= PAUSED;
            }
            status.duration = player.number(c"duration").unwrap_or_default();
            status.time = now;
            let target = match action {
                BACK => Some(now - 10.),
                FORWARD => Some(now + 10.),
                0..=1000 if status.duration > 0. => {
                    Some(status.duration * f64::from(action) / 1000.)
                }
                0..=1000 => {
                    status.flags |= SEEK_FAILED;
                    None
                }
                _ => None,
            };
            if let Some(target) = target {
                let end = if status.duration > 0. {
                    (status.duration - 0.1).max(0.)
                } else {
                    f64::MAX
                };
                let target = target.clamp(0., end);
                let value = CString::new(target.to_string())?;
                if player
                    .command(&[c"seek", &value, c"absolute+exact"])
                    .is_ok()
                {
                    status.time = target;
                } else {
                    status.flags |= SEEK_FAILED;
                }
            }
            if video && (refresh || !paused || target.is_some()) {
                refresh =
                    !player.screenshot(&mut status) || target.is_some() || player.flag(c"seeking");
            }
        } else {
            status.flags |= LOADING;
        }
        status.send(&mut control)?;
    }
}

fn probe() -> io::Result<()> {
    use std::{
        fs::{File, OpenOptions},
        net::UdpSocket,
        process::Command,
    };
    // Use harmless targets and require the filter to deny each operation.
    for error in [
        File::open("/etc/passwd").err(),
        OpenOptions::new().write(true).open("/dev/zero").err(),
        UdpSocket::bind("127.0.0.1:0").err(),
        Command::new("/bin/true").spawn().err(),
    ] {
        if !matches!(
            error.map(|e| e.kind()),
            Some(io::ErrorKind::PermissionDenied)
        ) {
            return Err(Error::other("media sandbox probe failed"));
        }
    }
    Ok(())
}
