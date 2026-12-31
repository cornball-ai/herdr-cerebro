// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Windows anonymous pipes are blocking. Drain stdout concurrently with
//! stdin and keep the deadline on the thread that owns the child.
use super::*;
use std::sync::mpsc;

pub(crate) fn output(
    mut cmd: Command,
    input: &[u8],
    limit: usize,
    deadline: Instant,
    mut check: impl FnMut() -> Result<()>,
) -> Result<(bool, Vec<u8>)> {
    check()?;
    if Instant::now() >= deadline {
        return Err(IO);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| IO)?;
    let result = (|| {
        // Receive a completion from both pipes, even when stdout closes
        // first. A non-pipe write error must never look like success.
        let (tx, rx) = mpsc::channel();
        let mut sent = input.is_empty();
        if let Some(mut stdin) = child.stdin.take() {
            let bytes = input.to_owned();
            let finished = tx.clone();
            thread::Builder::new()
                .spawn(move || {
                    let result = match stdin.write_all(&bytes) {
                        Ok(()) => Ok(None),
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
                            ) =>
                        {
                            Ok(None)
                        }
                        Err(_) => Err(IO),
                    };
                    drop(stdin);
                    let _ = finished.send(result);
                })
                .map_err(|_| IO)?;
        }
        let stdout = child.stdout.take().ok_or(IO)?;
        thread::Builder::new()
            .spawn(move || {
                let mut bytes = Vec::new();
                let result = stdout
                    .take((limit as u64).saturating_add(1))
                    .read_to_end(&mut bytes)
                    .ok()
                    .filter(|&n| n <= limit)
                    .map(|_| Some(bytes))
                    .ok_or(IO);
                let _ = tx.send(result);
            })
            .map_err(|_| IO)?;

        // Never join a pipe thread without a deadline. A descendant can
        // keep its end open even after the command itself has exited.
        let mut out = None;
        loop {
            check()?;
            let now = Instant::now();
            if now >= deadline {
                return Err(IO);
            }
            let tick = (deadline - now).min(Duration::from_millis(5));
            if !sent || out.is_none() {
                match rx.recv_timeout(tick) {
                    Ok(Ok(Some(bytes))) => out = Some(bytes),
                    Ok(Ok(None)) => sent = true,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    _ => return Err(IO),
                }
                continue;
            }
            if let Some(status) = child.try_wait().map_err(|_| IO)? {
                return Ok((status.success(), out.ok_or(IO)?));
            }
            thread::sleep(tick);
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_capture_and_early_close() -> Result<()> {
        let helper = || {
            #[cfg(windows)]
            let mut cmd = Command::new("cmd.exe");
            #[cfg(windows)]
            cmd.args(["/d", "/c", "echo ok&exit 3"]);
            #[cfg(unix)]
            let mut cmd = Command::new("sh");
            #[cfg(unix)]
            cmd.args(["-c", "echo ok; exit 3"]);
            cmd
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let (ok, bytes) = output(helper(), &vec![1; 512 * 1024], 4, deadline, || Ok(()))?;
        assert!(!ok);
        assert!(bytes == b"ok\n" || bytes == b"ok\r\n");
        assert!(output(helper(), &[], 1, deadline, || Ok(())).is_err());
        assert!(output(helper(), &[], 4, Instant::now(), || Ok(())).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn large_duplex_io_and_blocked_input() -> Result<()> {
        let data = vec![42; 512 * 1024];
        let deadline = Instant::now() + Duration::from_secs(4);
        let answer = output(Command::new("cat"), &data, data.len(), deadline, || Ok(()))?;
        assert_eq!(answer, (true, data.clone()));
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let start = Instant::now();
        assert!(output(cmd, &data, 1, start + Duration::from_millis(100), || Ok(())).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
        Ok(())
    }
}
