// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Only accept fixed-rate stereo PCM from the confined media worker.
//! Keep decoding, device setup and blocking reads off the sync thread.
use crate::Result;
use rodio::{DeviceSinkBuilder, buffer::SamplesBuffer};
use std::{
    io::Read,
    process::ChildStdout,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

pub(super) const OUTPUT: &str =
    "Could not open the desktop audio output. Check the selected speaker.";

// CPAL recovers from a buffer underrun and still plays without real-time priority.
fn output_error(failed: &AtomicBool, kind: rodio::CpalErrorKind) {
    use rodio::CpalErrorKind::{RealtimeDenied, Xrun};
    if !matches!(kind, Xrun | RealtimeDenied) {
        failed.store(true, Relaxed);
    }
}

pub(super) fn play(
    mut pipe: ChildStdout,
    failed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    // Silent video never opens a speaker. Wait for the first complete block.
    let mut block = [0u8; 1920];
    if pipe.read_exact(&mut block).is_err() {
        return Ok(());
    }
    let error = failed.clone();
    let mut device = DeviceSinkBuilder::from_default_device()
        .map_err(|_| OUTPUT)?
        .with_error_callback(move |e| output_error(&error, e.kind()))
        .open_sink_or_fallback()
        .map_err(|_| OUTPUT)?;
    device.log_on_drop(false);
    let player = rodio::Player::connect_new(device.mixer());
    // Prebuffer up to four blocks and allow that much catch-up after a
    // scheduler delay. Never accumulate credit while playback is paused.
    let burst = Duration::from_millis(30);
    let mut next = Instant::now() - burst;
    loop {
        // Cap the queue even if a broken decoder floods the pipe, or the
        // sound server stops consuming audio. Use an independent rate limit
        // for virtual devices that accept samples faster than real time.
        while player.len() >= 4 || Instant::now() < next {
            if stop.load(Relaxed) || failed.load(Relaxed) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(2));
        }
        if stop.load(Relaxed) || failed.load(Relaxed) {
            return Ok(());
        }
        let samples: Vec<_> = block
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.)
            .collect();
        player.append(SamplesBuffer::new(
            2.try_into().map_err(|_| OUTPUT)?,
            48000.try_into().map_err(|_| OUTPUT)?,
            samples,
        ));
        next = (next + Duration::from_millis(10)).max(Instant::now() - burst);
        if pipe.read_exact(&mut block).is_err() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fatal_output_errors_end_playback() {
        use rodio::CpalErrorKind::{DeviceNotAvailable, RealtimeDenied, Xrun};
        let failed = AtomicBool::new(false);
        for kind in [Xrun, RealtimeDenied] {
            output_error(&failed, kind);
            assert!(!failed.load(Relaxed));
        }
        output_error(&failed, DeviceNotAvailable);
        output_error(&failed, Xrun);
        assert!(failed.load(Relaxed));
    }
}
