// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    IO, Result, auth,
    history::accounts::{Accounts, Bars},
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    net::Shutdown,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tokio::time::timeout;
#[cfg(unix)]
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream as Peer},
};
#[cfg(windows)]
use uds_windows::UnixStream;
#[cfg(any(windows, test))]
mod polling;
#[cfg(windows)]
use polling::{Peer, UnixListener, read_request};

#[cfg(unix)]
async fn read_request(stream: &mut Peer, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    stream.take(limit as u64).read_to_end(&mut data).await?;
    Ok(data)
}

const FAILED: &str = "The local Matrix reader stopped. Reopen Chat or refresh.";
const WAIT: &str = "No confirmation from Matrix. Check the conversation before retrying.";
use crate::draft::{expire, runtime, take_body};
// The first versioned worker uses a distinct endpoint so a pre-handshake
// worker can drain without accepting a request intended for the new build.
// macOS gives us 103 bytes for a socket path, including the already long
// per-user TMPDIR and the profile hash. Keep the version in the short name.
const READER: &str = if cfg!(any(target_os = "macos", windows)) {
    "r2"
} else {
    "reader-v2.sock"
};
const AUDIO: &str = if cfg!(any(target_os = "macos", windows)) {
    "a"
} else {
    "audio.sock"
};
const RESTART: &str = "Finish the call, upload or sign-in before upgrading Matrix.";
// Each profile has its own sockets, worker lock and temporary call frames.
// The account lock still covers all profiles using the same Matrix store.
pub(crate) fn worker_dir() -> Result<std::path::PathBuf> {
    let dir = runtime()?;
    let Some(home) = cerebro_core::gallery_home()? else {
        #[cfg(windows)]
        return Err("Matrix requires a verified Windows Herdr profile.");
        #[cfg(unix)]
        return Ok(dir);
    };
    // Video renders many frames per second. Compute the suffix once per process.
    static HASH: std::sync::OnceLock<Result<String>> = std::sync::OnceLock::new();
    let hash = HASH
        .get_or_init(|| cerebro_core::process::sha256(home.as_os_str().as_encoded_bytes()))
        .as_ref()
        .map_err(|e| *e)?;
    let scoped = profile_path(&dir, hash)?;
    if scoped.is_symlink() {
        return Err(IO);
    }
    crate::ensure(&scoped)?;
    #[cfg(windows)]
    cerebro_core::windows::private_directory(&scoped)?;
    Ok(scoped)
}

fn profile_path(dir: &std::path::Path, hash: &str) -> Result<std::path::PathBuf> {
    let scoped = dir.join(format!("g-{}", &hash[..24]));
    #[cfg(windows)]
    if [READER, AUDIO]
        .iter()
        .any(|name| scoped.join(name).to_str().is_none_or(|p| p.len() > 107))
    {
        return Err("The Matrix socket path is too long for Windows.");
    }
    #[cfg(target_os = "macos")]
    if [READER, AUDIO]
        .iter()
        .any(|name| scoped.join(name).as_os_str().len() > 103)
    {
        return Err("The Matrix socket path is too long. Check TMPDIR.");
    }
    Ok(scoped)
}

fn socket() -> Result<UnixStream> {
    let dir = worker_dir()?;
    let path = dir.join(READER);
    if let Ok(s) = UnixStream::connect(&path) {
        return Ok(s);
    }
    let mut cmd = Command::new(env::current_exe().map_err(|_| IO)?);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    {
        cerebro_core::windows::isolate_worker_pipes()
            .map_err(|_| "Could not detach the Matrix worker from the calling process.")?;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .arg("--worker")
        .env("CEREBRO_RUST_PREVIEW", "1")
        .env("TWAYBLADE_HERDR", "1")
        .env("TWAYBLADE_HERDR_KEYRING", auth::scope())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        if let Ok(s) = UnixStream::connect(&path) {
            return Ok(s);
        }
        let _ = child.try_wait();
        std::thread::sleep(Duration::from_millis(45));
    }
    Err(FAILED)
}
// A cold reader may need several seconds to start. Allow the same 10 s
// queue as a call click, reserving 3 s to reply within the client's 50 s.
// File uploads have a separate transfer budget after this initial dispatch.
const EXPIRED: &str = "This Matrix action expired in the queue. Try again.";
fn check_queue(action: &str, issued: &Value, now: u64) -> Result<Duration> {
    let limit = Duration::from_secs(43);
    if action == "copy-image" {
        return issued
            .as_u64()
            .and_then(|then| now.checked_sub(then))
            .filter(|age| *age <= 2000)
            .map(|_| Duration::from_secs(3))
            .ok_or(EXPIRED);
    }
    if !matches!(
        action,
        "send"
            | "react"
            | "room-update"
            | "room-create"
            | "member-chat"
            | "accept"
            | "decline"
            | "plain-on"
            | "plain-off"
            | "confirm-group"
    ) {
        return Ok(limit);
    }
    let age = issued
        .as_u64()
        .and_then(|then| now.checked_sub(then))
        .filter(|age| *age <= 10_000)
        .ok_or(EXPIRED)?;
    Ok(limit.min(Duration::from_millis(47_000 - age)))
}

pub fn call(build: &str, args: Vec<String>) -> Result<Value> {
    if args.len() != 4 {
        return Err(FAILED);
    }
    let issued = twayblade_core::calls::ringing::now_ms();
    let body = if matches!(
        args[0].as_str(),
        "send" | "react" | "room-update" | "room-create" | "room-search" | "member-chat"
    ) || (args[0] == "settings" && !args[3].is_empty())
    {
        take_body(&args[3])?
    } else if args[0] == "audio" {
        json!({"issued":issued})
    } else {
        Value::Null
    };
    let audio = matches!(
        args[0].as_str(),
        "call-control" | "call-bar" | "call-preview"
    );
    // Keep the original issue time even across a reader upgrade.
    let req = json!({"build":build,"args":args,"body":body,"issued":issued});
    let reply = exchange(&req, audio)?;
    // Only an explicit pre-dispatch rejection is safe to retry. Never
    // repeat a send after a lost reply, a timeout or a connection reset.
    if !audio && reply == json!({"workerRestart":true}) {
        let retry = exchange(&req, false)?;
        if retry == reply {
            return Err(FAILED);
        }
        return Ok(retry);
    }
    Ok(reply)
}

fn exchange(request: &Value, audio: bool) -> Result<Value> {
    let mut s = if audio {
        UnixStream::connect(worker_dir()?.join(AUDIO)).map_err(|_| FAILED)?
    } else {
        socket()?
    };
    let wait = if audio {
        3
    } else if request["body"]["file"].is_null() {
        50
    } else {
        235
    };
    s.set_read_timeout(Some(Duration::from_secs(wait)))
        .map_err(|_| FAILED)?;
    s.set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|_| FAILED)?;
    s.write_all(request.to_string().as_bytes())
        .map_err(|_| FAILED)?;
    s.shutdown(Shutdown::Write).map_err(|_| FAILED)?;
    let mut bytes = Vec::new();
    std::io::Read::take(s, 8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|_| WAIT)?;
    serde_json::from_slice(&bytes).map_err(|_| WAIT)
}
pub fn serve(build: &str) -> Result<()> {
    cerebro_core::check_activation()?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(3)
        .build()
        .map_err(|_| IO)?;
    // Keep both locks until sync and media tasks are gone. Only then
    // acknowledge a build change to the caller on the old connection.
    let mut guard = None;
    let mut worker = None;
    let switched = rt.block_on(run(build, &mut guard, &mut worker))?;
    drop(rt);
    drop(guard);
    drop(worker);
    if let Some((mut stream, reply)) = switched {
        stream.set_nonblocking(false).map_err(|_| IO)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|_| IO)?;
        stream.write_all(&reply).map_err(|_| IO)?;
    }
    Ok(())
}
async fn audio(socket: UnixListener, bar: Bars) {
    while let Ok((mut stream, _)) = socket.accept().await {
        let result = timeout(Duration::from_secs(2), async {
            let data = read_request(&mut stream, 512).await.map_err(|_| IO)?;
            let req = serde_json::from_slice(&data).map_err(|_| IO)?;
            cerebro_core::check_activation()?;
            bar.request(&req).await
        })
        .await
        .unwrap_or(Err(FAILED));
        respond(&mut stream, result).await;
    }
}

async fn run(
    build: &str,
    guard: &mut Option<File>,
    worker: &mut Option<File>,
) -> Result<Option<(UnixStream, Vec<u8>)>> {
    let dir = worker_dir()?;
    let mut options = File::options();
    #[cfg(unix)]
    options.mode(0o600);
    let lock = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("worker.lock"))
        .map_err(|_| IO)?;
    #[cfg(windows)]
    cerebro_core::windows::identity(&lock)?;
    if lock.try_lock().is_err() {
        return Ok(None);
    }
    *worker = Some(lock);
    if let Ok(home) = crate::app_home() {
        crate::call_video::cleanup(&dir, &home.join("private-room"));
    }
    let path = dir.join(READER);
    if path.exists() {
        fs::remove_file(&path).map_err(|_| IO)?;
    }
    let listener = UnixListener::bind(&path).map_err(|_| IO)?;
    let controls = dir.join(AUDIO);
    if controls.exists() {
        fs::remove_file(&controls).map_err(|_| IO)?;
    }
    let mut state = Accounts::default();
    tokio::spawn(audio(
        UnixListener::bind(&controls).map_err(|_| IO)?,
        state.bars.clone(),
    ));
    if let Ok(home) = crate::app_home() {
        let private = home.join("private-room");
        crate::media::Gallery::cleanup(&private)?;
        crate::avatars::prune(&private.join("avatars"), std::time::SystemTime::now());
    }
    let mut switched = None;
    let mut manager = crate::settings::Manager::default();
    expire();
    #[cfg(target_os = "linux")]
    crate::clipboard::expire(&runtime()?);
    let mut cleanup = Instant::now();
    let mut transfers = tokio::task::JoinSet::new();
    const IDLE: Duration = Duration::from_secs(28);
    // Revocation can leave an otherwise idle worker holding the account
    // lock. Check the marker during idle time only for stock profiles.
    let gallery = cerebro_core::gallery_home()?.is_some();
    let tick = if gallery {
        Duration::from_secs(1)
    } else {
        IDLE
    };
    let mut idle = Instant::now();
    loop {
        while transfers.try_join_next().is_some() {}
        let (mut stream, _) = match timeout(tick, listener.accept()).await {
            Ok(Ok(pair)) => pair,
            Err(_) if idle.elapsed() < IDLE && cerebro_core::check_activation().is_ok() => {
                continue;
            }
            // Call controls use their own socket and do not reset this timer.
            Err(_)
                if !transfers.is_empty()
                    || manager.busy()
                    || (manager.awaiting_login(Instant::now())
                        && cerebro_core::check_activation().is_ok())
                    || state.in_call().await =>
            {
                continue;
            }
            _ => break,
        };
        if cleanup.elapsed() > Duration::from_secs(30) {
            expire();
            cleanup = Instant::now();
        }
        let mut deferred = None;
        let mut restart = false;
        let result: Result<Value> = timeout(Duration::from_secs(43), async {
            let data = read_request(&mut stream, 96_000).await.map_err(|_| IO)?;
            let req: Value = serde_json::from_slice(&data).map_err(|_| IO)?;
            if req["build"].as_str().ok_or(IO)? != build {
                if !transfers.is_empty() || manager.busy() || state.in_call().await {
                    return Err(RESTART);
                }
                restart = true;
                return Ok(json!({"workerRestart":true}));
            }
            cerebro_core::check_activation()?;
            let action = req["args"][0].as_str().ok_or(IO)?;
            let check_age = || {
                check_queue(
                    action,
                    &req["issued"],
                    twayblade_core::calls::ringing::now_ms(),
                )
            };
            check_age()?;
            let verify = action == "settings"
                && req["args"][1] == "matrix"
                && req["args"][2] == "verification";
            if action == "settings" && !verify {
                if req["args"][1] != "matrix" {
                    return Err(IO);
                }
                let op = req["args"][2].as_str().ok_or(IO)?;
                if matches!(op, "switch" | "login") && guard.is_none() {
                    *guard = Some(auth::acquire()?);
                }
                let mut data = manager.request(op, &req["body"]).await?;
                state.settings(&mut data, op);
                return Ok(data);
            }
            if guard.is_none() {
                *guard = Some(auth::acquire()?);
            }
            // The browser task temporarily owns the store it is creating.
            // Existing readers can continue without opening that store.
            if !manager.busy() {
                state.connect(guard.as_ref().ok_or(IO)?).await?;
            }
            if verify {
                return state.verification(&req["body"]).await;
            }
            // Include restoration time when bounding the remaining request.
            timeout(check_age()?, state.request(&req, &mut deferred))
                .await
                .unwrap_or(Err(WAIT))
        })
        .await
        .unwrap_or(Err(WAIT));
        // Leave the worker available for room changes and playback polls.
        if let Some(job) = deferred {
            transfers.spawn(async move {
                let result = timeout(Duration::from_secs(180), job)
                    .await
                    .unwrap_or(Err(WAIT));
                respond(&mut stream, result).await;
            });
        } else {
            if restart {
                let reply = serde_json::to_vec(&result?).map_err(|_| IO)?;
                switched = Some((stream.into_std().map_err(|_| IO)?, reply));
                break;
            }
            respond(&mut stream, result).await;
        }
        idle = Instant::now();
    }
    expire();
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(controls);
    Ok(switched)
}

async fn respond(stream: &mut Peer, result: Result<Value>) {
    let value = result.unwrap_or_else(|e| json!({"error":e}));
    let _ = timeout(
        Duration::from_secs(3),
        stream.write_all(value.to_string().as_bytes()),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn private_profile_sockets_fit_darwin() -> Result<()> {
        let root = std::path::Path::new(
            "/private/var/folders/xx/abcdefghijklmnopqrstuvwxyz123456/T/cerebro",
        );
        let a = profile_path(root, &"a".repeat(64))?;
        let b = profile_path(root, &"b".repeat(64))?;
        assert_ne!(a, b);
        for name in [READER, AUDIO] {
            assert!(a.join(name).as_os_str().len() <= 103);
        }
        assert!(profile_path(&root.join("x".repeat(32)), &"a".repeat(64)).is_err());
        Ok(())
    }

    #[test]
    fn clipboard_does_not_replay_a_late_click() {
        assert!(check_queue("copy-image", &json!(1), 2001).is_ok());
        for bad in [json!(0), json!(2002), Value::Null] {
            assert_eq!(check_queue("copy-image", &bad, 2001), Err(EXPIRED));
        }
    }

    #[test]
    fn queued_actions_require_a_recent_client_stamp() {
        for action in [
            "send",
            "react",
            "room-update",
            "room-create",
            "member-chat",
            "accept",
            "decline",
            "plain-on",
            "plain-off",
            "confirm-group",
        ] {
            assert_eq!(
                check_queue(action, &json!(11000), 11000),
                Ok(Duration::from_secs(43))
            );
            assert_eq!(
                check_queue(action, &json!(1000), 11000),
                Ok(Duration::from_secs(37))
            );
            for invalid in [Value::Null, json!(999), json!(11001), json!("11000")] {
                assert_eq!(
                    check_queue(action, &invalid, 11000),
                    Err(EXPIRED),
                    "{action}"
                );
            }
        }
        for action in ["state", "badge", "list", "room-search"] {
            assert_eq!(
                check_queue(action, &Value::Null, 6000),
                Ok(Duration::from_secs(43))
            );
        }
    }

    // Exercise the reader protocol in an isolated runtime. An outdated
    // worker must reject even a send before loading an account.
    #[cfg(unix)]
    #[test]
    fn upgrade_releases_the_worker_lock_before_retry() -> Result<()> {
        if env::var_os("CEREBRO_TEST_READER").is_some() {
            return serve("old");
        }
        let home = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        cerebro_core::ensure(&home)?;
        let mut child = Command::new(env::current_exe().map_err(|_| IO)?)
            .args([
                "--exact",
                "service::tests::upgrade_releases_the_worker_lock_before_retry",
            ])
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &home)
            .env("TMPDIR", &home)
            .env("CEREBRO_TEST_READER", "1")
            .spawn()
            .map_err(|_| IO)?;
        let result = (|| {
            let path = home.join("cerebro").join(READER);
            let until = Instant::now() + Duration::from_secs(4);
            while !path.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            // A request buffered before the client went away must be
            // refused before the account is opened, even for uploads.
            let mut stale = UnixStream::connect(&path).map_err(|_| IO)?;
            stale
                .set_read_timeout(Some(Duration::from_secs(4)))
                .map_err(|_| IO)?;
            stale
                .write_all(
                    br#"{"build":"old","args":["send","","",""],"issued":1,"body":{"file":{}}}"#,
                )
                .map_err(|_| IO)?;
            stale.shutdown(Shutdown::Write).map_err(|_| IO)?;
            let expired: Value = serde_json::from_reader(stale).map_err(|_| IO)?;
            assert_eq!(
                expired["error"],
                "This Matrix action expired in the queue. Try again."
            );
            let mut stream = UnixStream::connect(&path).map_err(|_| IO)?;
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .map_err(|_| IO)?;
            stream
                .write_all(br#"{"build":"new","args":["send","","",""]}"#)
                .map_err(|_| IO)?;
            stream.shutdown(Shutdown::Write).map_err(|_| IO)?;
            let reply: Value = serde_json::from_reader(stream).map_err(|_| IO)?;
            assert_eq!(reply, json!({"workerRestart":true}));
            assert!(!path.exists());
            File::open(home.join("cerebro/worker.lock"))
                .map_err(|_| IO)?
                .try_lock()
                .map_err(|_| IO)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|_| IO)?;
        fs::remove_dir_all(home).map_err(|_| IO)?;
        assert!(status.success());
        result
    }
}
