// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One hc process per verified action. Never reconnect or replay a partial request.
use crate::Result;
use serde_json::{Value, json};
use std::{env, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    runtime::{Builder, Runtime},
    time::timeout,
};

pub const CORE: &str = "Cannot verify the running program in Herdr Core.";
pub const BLOCKED: &str = "Check Terminal for a prompt or a change in status.";
const UNKNOWN: &str = "Delivery unconfirmed. Check Terminal before retrying.";
const MAX_REPLY: u64 = 2_000_000;
const WRITE_TIMEOUT: Duration = Duration::from_secs(4);
const READ_TIMEOUT: Duration = Duration::from_secs(9);
// Core can wait up to a minute for the person at the keyboard to finish typing.
const SEND_TIMEOUT: Duration = Duration::from_secs(72);

// The Windows Core zip can contain herdr-core.exe without the hc alias.
// Herdr puts the selected Core's directory first. Respect that order even
// when a second installation has an hc.exe farther down PATH.
#[cfg(any(windows, test))]
fn windows_core(dirs: impl Iterator<Item = std::path::PathBuf>) -> Result<std::path::PathBuf> {
    dirs.filter(|p| p.is_absolute())
        .flat_map(|dir| [dir.join("hc.exe"), dir.join("herdr-core.exe")])
        .find(|p| p.is_file())
        .ok_or(CORE)
}

pub fn command() -> Result<std::process::Command> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let path = env::var_os("PATH").ok_or(CORE)?;
        let mut cmd = std::process::Command::new(windows_core(env::split_paths(&path))?);
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        Ok(cmd)
    }
    #[cfg(unix)]
    Ok(std::process::Command::new("hc"))
}

#[test]
fn prefer_the_selected_windows_core_over_another_installation() -> std::io::Result<()> {
    let parent = env::temp_dir().join(format!("Core test {}", uuid::Uuid::new_v4()));
    let first = parent.join("one");
    let second = parent.join("two");
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir(&second)?;
    let dirs = || [std::path::PathBuf::from("."), first.clone(), second.clone()].into_iter();
    assert_eq!(windows_core(dirs()), Err(CORE));
    std::fs::write(second.join("hc.exe"), "")?;
    std::fs::write(first.join("herdr-core.exe"), "")?;
    assert_eq!(windows_core(dirs()), Ok(first.join("herdr-core.exe")));
    std::fs::write(first.join("hc.exe"), "")?;
    assert_eq!(windows_core(dirs()), Ok(first.join("hc.exe")));
    std::fs::remove_dir_all(parent)
}

pub struct Core {
    child: Child,
    output: BufReader<ChildStdout>,
    runtime: Runtime,
    id: u64,
}

impl Core {
    pub fn connect() -> Result<Self> {
        let name = match env::var("HC_SESSION") {
            Ok(name) => name,
            Err(env::VarError::NotPresent) => "default".to_owned(),
            Err(_) => return Err(CORE),
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(CORE);
        }
        Self::spawn(
            Command::from(command()?)
                .arg("connect")
                .env("HC_SESSION", name),
        )
    }

    fn spawn(command: &mut Command) -> Result<Self> {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| CORE)?;
        let mut child = {
            let _guard = runtime.enter();
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                // Keep terminal details out of desktop logs and never block on stderr.
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| CORE)?
        };
        let output = BufReader::new(child.stdout.take().ok_or(CORE)?);
        Ok(Self {
            child,
            output,
            runtime,
            id: 0,
        })
    }

    pub fn submit(mut self, params: Value) -> Result<Value> {
        let result = self.rpc("terminal.send", params)?;
        if !result["turn"].is_u64() {
            return Err(UNKNOWN);
        }
        Ok(json!({"sent":true}))
    }

    pub fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        let sending = method == "terminal.send";
        let limit = if sending { SEND_TIMEOUT } else { READ_TIMEOUT };
        match self.exchange(method, params, limit) {
            // An unavailable bridge during verification never saw a prompt.
            Err(UNKNOWN) if !sending => Err(CORE),
            result => result,
        }
    }

    fn exchange(&mut self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        self.id += 1;
        let mut request = serde_json::to_vec(&json!({
            "jsonrpc":"2.0", "id":self.id, "method":method, "params":params
        }))
        .map_err(|_| CORE)?;
        request.push(b'\n');
        let input = self.child.stdin.as_mut().ok_or(CORE)?;
        self.runtime.block_on(async {
            timeout(WRITE_TIMEOUT, input.write_all(&request))
                .await
                .map_err(|_| UNKNOWN)?
                .map_err(|_| UNKNOWN)?;
            let mut reply = Vec::new();
            let mut output = (&mut self.output).take(MAX_REPLY);
            timeout(limit, output.read_until(b'\n', &mut reply))
                .await
                .map_err(|_| UNKNOWN)?
                .map_err(|_| UNKNOWN)?;
            decode(&reply, self.id)
        })
    }
}

fn decode(line: &[u8], id: u64) -> Result<Value> {
    if !line.ends_with(b"\n") {
        return Err(UNKNOWN);
    }
    let mut msg: Value = serde_json::from_slice(line).map_err(|_| UNKNOWN)?;
    if msg["id"] != id || msg["jsonrpc"] != "2.0" {
        return Err(UNKNOWN);
    }
    if matches!(
        msg["error"]["data"]["kind"].as_str(),
        Some("blocked" | "status_mismatch")
    ) {
        return Err(BLOCKED);
    }
    if !msg["error"].is_null() || !msg["result"].is_object() {
        return Err(UNKNOWN);
    }
    Ok(msg["result"].take())
}

impl Drop for Core {
    fn drop(&mut self) {
        // wait closes stdin, letting hc exit on EOF. Reap a stuck bridge as well.
        self.runtime.block_on(async {
            if !matches!(
                timeout(Duration::from_millis(200), self.child.wait()).await,
                Ok(Ok(_))
            ) {
                let _ = self.child.kill().await;
            }
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn timeout_reaps_a_child_that_ignores_eof() -> Result<()> {
    // A silent stand-in for a hung hc. The test waits only on the RPC deadline.
    let mut core = Core::spawn(Command::new("/bin/sleep").arg("30"))?;
    let pid = core.child.id().ok_or(CORE)?;
    let reply = core.exchange("terminal.send", json!({}), Duration::from_millis(20));
    assert_eq!(reply, Err(UNKNOWN));
    drop(core);
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    Ok(())
}
