// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Use only generated clips and a staged worker. Never open a real audio device.
use cerebro_media::*;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::PathBuf,
    process::Stdio,
    thread,
    time::Duration,
};

#[test]
#[ignore = "requires a staged Linux bundle and CEREBRO_TEST_CLIPS"]
fn staged_playback() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("CEREBRO_TEST_BUNDLE").unwrap());
    let clips = PathBuf::from(env::var_os("CEREBRO_TEST_CLIPS").unwrap());
    assert!(worker(&root).arg("--probe").status()?.success());
    for (name, format, video) in [
        ("test.mp3", "mp3", false),
        ("test.mp4", "mov", true),
        ("av.mp4", "mov", true),
        ("test.webm", "matroska", true),
        ("test.m4a", "mov", false),
        ("test.ogg", "ogg", false),
        ("opus.ogg", "ogg", false),
        ("test.wav", "wav", false),
        ("test.flac", "flac", false),
    ] {
        eprintln!("playing {name}");
        let data = fs::read(clips.join(name))?;
        let (mut control, child_side) = UnixStream::pair()?;
        control.set_read_timeout(Some(Duration::from_secs(3)))?;
        control.set_write_timeout(Some(Duration::from_secs(3)))?;
        let mut child = worker(&root)
            .stdin(Stdio::from(OwnedFd::from(child_side)))
            .stdout(Stdio::piped())
            .spawn()?;
        let mut audio = child.stdout.take().unwrap();
        let sound = thread::spawn(move || {
            let mut samples = 0;
            let mut block = [0u8; 3840];
            while audio.read_exact(&mut block).is_ok() {
                samples += block.iter().filter(|v| **v != 0).count();
                thread::sleep(Duration::from_millis(20));
            }
            samples
        });
        let result = (|| -> io::Result<()> {
            assert_eq!(read::<4>(&mut control)?, READY);
            control.write_all(&(data.len() as u64).to_le_bytes())?;
            let kind = FORMATS.iter().position(|&k| k == format).unwrap();
            control.write_all(&[kind as u8, video as u8])?;
            control.write_all(&data)?;
            let mut frames = 0;
            for action in [POLL, POLL, POLL, PAUSE, 500, POLL, PAUSE, POLL] {
                thread::sleep(Duration::from_millis(160));
                control.write_all(&action.to_le_bytes())?;
                let status = Status::receive(&mut control, video)?;
                eprintln!(
                    "{} {:.2}/{:.2} {}x{}",
                    status.flags, status.time, status.duration, status.width, status.height
                );
                frames += usize::from(status.width != 0 && status.bgra.iter().any(|v| *v != 0));
                if action == 500 {
                    assert!(status.duration > 13.0 && status.flags == PAUSED);
                }
            }
            assert!(!video || frames > 0);
            Ok(())
        })();
        let _ = child.kill();
        child.wait()?;
        let samples = sound.join().unwrap();
        eprintln!("{samples} nonzero audio bytes");
        result?;
        assert!((video && name != "av.mp4") || samples > 0);
    }
    Ok(())
}
