// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Result;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

const MIC: &str = "Could not reserve the desktop microphone.";

// Dictation and calls run in separate processes on the same desktop.
pub fn acquire() -> Result<fs::File> {
    microphone_lock(&crate::draft::runtime()?.join("microphone.lock"))
}

fn microphone_lock(path: &std::path::Path) -> Result<fs::File> {
    if path.is_symlink() {
        return Err(MIC);
    }
    let mut options = fs::File::options();
    #[cfg(unix)]
    options.mode(0o600);
    let lock = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| MIC)?;
    #[cfg(windows)]
    crate::windows::identity(&lock).map_err(|_| MIC)?;
    lock.try_lock()
        .map_err(|_| "The microphone is already in use.")?;
    Ok(lock)
}

#[test]
fn lock_is_exclusive_and_releases_on_close() -> Result<()> {
    use std::time::{Duration, Instant};
    use uuid::Uuid;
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
