// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Run local commands with bounded output, cancellation and a wall-clock deadline.
use crate::{IO, Result};
use std::{
    io::{ErrorKind, Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(any(windows, test))]
mod pipes;
#[cfg(windows)]
pub(crate) use pipes::output;

pub fn pipe(cmd: Command, data: &[u8]) -> Result<Vec<u8>> {
    pipe_for(cmd, data, Duration::from_secs(35))
}

pub fn pipe_for(cmd: Command, data: &[u8], timeout: Duration) -> Result<Vec<u8>> {
    run(cmd, data, 8192, Instant::now() + timeout, || Ok(()))
}

/// Capture a helper's stdout with closed input and discarded stderr.
/// A nonzero exit is distinct from a timeout, I/O error or oversized response.
pub fn capture(cmd: Command, limit: usize, deadline: Instant) -> Result<(bool, Vec<u8>)> {
    output(cmd, &[], limit, deadline, || Ok(()))
}

pub(crate) fn run(
    cmd: Command,
    input: &[u8],
    limit: usize,
    deadline: Instant,
    check: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    let (ok, bytes) = output(cmd, input, limit, deadline, check)?;
    ok.then_some(bytes).ok_or(IO)
}

// Nonblocking IO lets the deadline also cover a command that never reads
// stdin, fills stdout first, or leaves a descriptor open in a descendant.
#[cfg(unix)]
pub(crate) fn output(
    mut cmd: Command,
    mut input: &[u8],
    limit: usize,
    deadline: Instant,
    mut check: impl FnMut() -> Result<()>,
) -> Result<(bool, Vec<u8>)> {
    use std::{
        net::Shutdown,
        os::{fd::OwnedFd, unix::net::UnixStream},
    };
    check()?;
    if Instant::now() >= deadline {
        return Err(IO);
    }
    // Independent endpoints keep unread stdin from resetting stdout on exit.
    let (mut writer, stdin) = UnixStream::pair().map_err(|_| IO)?;
    let (mut stream, stdout) = UnixStream::pair().map_err(|_| IO)?;
    writer.set_nonblocking(true).map_err(|_| IO)?;
    stream.set_nonblocking(true).map_err(|_| IO)?;
    let mut child = cmd
        .stdin(OwnedFd::from(stdin))
        .stdout(OwnedFd::from(stdout))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| IO)?;
    drop(cmd);
    let result = (|| {
        let mut out = Vec::new();
        let mut buf = [0u8; 32768];
        let mut sent = false;
        let mut eof = false;
        loop {
            check()?;
            if Instant::now() >= deadline {
                return Err(IO);
            }
            let mut progress = false;
            if !input.is_empty() {
                match writer.write(input) {
                    Ok(0) => return Err(IO),
                    Ok(n) => {
                        input = &input[n..];
                        progress = true;
                    }
                    // Like Command::output, accept early stdin closure. Still
                    // require complete stdout and a successful exit.
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
                        ) =>
                    {
                        input = &[];
                        sent = true;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => return Err(IO),
                }
            }
            if !sent && input.is_empty() {
                let _ = writer.shutdown(Shutdown::Write);
                sent = true;
            }
            if !eof {
                match stream.read(&mut buf) {
                    Ok(0) => eof = true,
                    Ok(n) if out.len() + n <= limit => {
                        out.extend_from_slice(&buf[..n]);
                        progress = true;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    _ => return Err(IO),
                }
            }
            if eof && let Some(status) = child.try_wait().map_err(|_| IO)? {
                return Ok((status.success(), out));
            }
            if !progress {
                thread::sleep(Duration::from_millis(3));
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub fn sha256(data: &[u8]) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(format!("{:x}", Sha256::digest(data)))
}

#[test]
fn installer_hash_is_portable() -> Result<()> {
    assert_eq!(
        sha256(b"abc")?,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn capture_distinguishes_exit_from_limit_or_expiry() -> Result<()> {
        let helper = || {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "printf abc; exit 1"]);
            cmd
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        assert_eq!(capture(helper(), 3, deadline)?, (false, b"abc".to_vec()));
        assert!(capture(helper(), 2, deadline).is_err());
        assert!(capture(helper(), 3, Instant::now()).is_err());
        Ok(())
    }

    #[test]
    fn unread_stdin_does_not_discard_stdout() -> Result<()> {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo ok"]);
        assert_eq!(pipe(cmd, &vec![0; 512 * 1024])?, b"ok\n");
        Ok(())
    }
    #[test]
    fn stalled_io_is_bounded() {
        let start = Instant::now();
        let mut sleeper = Command::new("sleep");
        sleeper.arg("10");
        assert!(
            run(
                sleeper,
                &vec![0; 1024 * 512],
                1,
                start + Duration::from_millis(100),
                || Ok(())
            )
            .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn output_is_drained_while_sending_and_never_truncated() -> Result<()> {
        let data = vec![42; 512 * 1024];
        let out = run(
            Command::new("cat"),
            &data,
            data.len(),
            Instant::now() + Duration::from_secs(3),
            || Ok(()),
        )?;
        assert_eq!(out, data);
        assert!(pipe(Command::new("cat"), &data).is_err());
        Ok(())
    }
}
