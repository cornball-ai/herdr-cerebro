// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tokio has no Windows AF_UNIX listener. Keep both sockets local and
//! nonblocking so a request deadline cancels the read or write immediately.
//! Exercise the same adapter against std's Unix sockets in the Linux tests.
use super::UnixStream;
#[cfg(unix)]
use std::os::unix::net::UnixListener as Listener;
use std::{
    io::{self, ErrorKind, Read, Write},
    path::Path,
    time::Duration,
};
#[cfg(windows)]
use uds_windows::UnixListener as Listener;

pub(super) struct UnixListener(Listener);
pub(super) struct Peer(UnixStream);

async fn retry<T>(millis: u64, mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match attempt() {
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                tokio::time::sleep(Duration::from_millis(millis)).await;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => tokio::task::yield_now().await,
            result => return result,
        }
    }
}

impl UnixListener {
    pub(super) fn bind(path: &Path) -> io::Result<Self> {
        let listener = Listener::bind(path)?;
        listener.set_nonblocking(true)?;
        Ok(Self(listener))
    }

    pub(super) async fn accept(&self) -> io::Result<(Peer, ())> {
        let (stream, _) = retry(20, || self.0.accept()).await?;
        stream.set_nonblocking(true)?;
        Ok((Peer(stream), ()))
    }
}

pub(super) async fn read_request(peer: &mut Peer, limit: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    while data.len() < limit {
        let take = buf.len().min(limit - data.len());
        let n = retry(2, || peer.0.read(&mut buf[..take])).await?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
    }
    Ok(data)
}

impl Peer {
    pub(super) fn into_std(self) -> io::Result<UnixStream> {
        self.0.set_nonblocking(false)?;
        Ok(self.0)
    }

    pub(super) async fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = retry(2, || self.0.write(bytes)).await?;
            if n == 0 {
                return Err(ErrorKind::WriteZero.into());
            }
            bytes = &bytes[n..];
        }
        Ok(())
    }
}

#[tokio::test]
async fn cancelled_accept_and_partial_read_leave_the_socket_usable() -> io::Result<()> {
    use std::net::Shutdown;
    use tokio::time::timeout;
    let path = std::env::temp_dir().join(format!("s-{}", uuid::Uuid::new_v4().as_u64_pair().0));
    let listener = UnixListener::bind(&path)?;
    let short = Duration::from_millis(8);
    assert!(timeout(short, listener.accept()).await.is_err());
    let mut client = UnixStream::connect(&path)?;
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    let (mut peer, _) = listener.accept().await?;
    assert!(timeout(short, read_request(&mut peer, 512)).await.is_err());
    client.write_all(b"first")?;
    let finish = async {
        tokio::task::yield_now().await;
        client.write_all(b"second")?;
        client.shutdown(Shutdown::Write)
    };
    let (data, sent) = tokio::join!(read_request(&mut peer, 8), finish);
    sent?;
    assert_eq!(data?, b"firstsec");
    assert_eq!(read_request(&mut peer, 512).await?, b"ond");
    peer.write_all(b"reply").await?;
    drop(peer.into_std()?);
    let mut reply = Vec::new();
    client.read_to_end(&mut reply)?;
    assert_eq!(reply, b"reply");
    drop(listener);
    std::fs::remove_file(path)
}
