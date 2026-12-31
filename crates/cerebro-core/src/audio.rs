// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local audio controls live only in the verified per-user runtime directory.
use crate::{IO, Result, draft};
use std::{fs, os::unix::net::UnixDatagram, path::PathBuf, process::Command, time::Instant};
use uuid::Uuid;

pub enum Channel {
    Dictation,
    Playback,
}

pub struct Control {
    pub socket: UnixDatagram,
    path: PathBuf,
}

impl Channel {
    fn path(&self, id: Uuid) -> Result<PathBuf> {
        let name = match self {
            Self::Dictation => "record",
            Self::Playback => "play",
        };
        Ok(draft::runtime()?.join(format!("{name}-{id}")))
    }
    pub fn listen(&self, id: Uuid) -> Result<Control> {
        Control::bind(self.path(id)?)
    }
    pub fn send(&self, id: Uuid, op: u8) -> Result<()> {
        let path = self.path(id)?;
        UnixDatagram::unbound()
            .and_then(|s| s.send_to(&[op], path))
            .map_err(|_| IO)?;
        Ok(())
    }
}

impl Control {
    fn bind(path: PathBuf) -> Result<Self> {
        let socket = UnixDatagram::bind(&path).map_err(|_| IO)?;
        let control = Self { socket, path };
        control.socket.set_nonblocking(true).map_err(|_| IO)?;
        Ok(control)
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

const CANCEL: &str = "Speech stopped.";

pub fn run(
    command: Command,
    input: &[u8],
    cancel: &UnixDatagram,
    deadline: Instant,
    error: &'static str,
) -> Result<Vec<u8>> {
    crate::process::run(command, input, 8 * 1024 * 1024, deadline, || {
        // A microphone heartbeat may arrive just after Finish.
        let mut op = [0];
        if cancel.recv(&mut op).is_ok() && op[0] != b'P' {
            return Err(CANCEL);
        }
        Ok(())
    })
    .map_err(|e| if e == CANCEL { CANCEL } else { error })
}

#[test]
fn private_controls_cancel_and_clean_up() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    crate::ensure(&root)?;
    assert_eq!(
        fs::metadata(&root).map_err(|_| IO)?.permissions().mode() & 0o077,
        0
    );
    let path = root.join("play");
    let control = Control::bind(path.clone())?;
    assert!(Control::bind(path.clone()).is_err());
    UnixDatagram::unbound()
        .and_then(|s| s.send_to(b"C", &path))
        .map_err(|_| IO)?;
    let deadline = Instant::now() + std::time::Duration::from_secs(2);
    assert_eq!(
        run(Command::new("cat"), b"", &control.socket, deadline, IO),
        Err(CANCEL)
    );
    assert_eq!(
        run(Command::new("cat"), b"pcm", &control.socket, deadline, IO)?,
        b"pcm"
    );
    drop(control);
    fs::remove_dir(root).map_err(|_| IO)
}
