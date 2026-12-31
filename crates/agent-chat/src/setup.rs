// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Explicit installation from the running package. Neither a reader poll nor
//! reconnecting a machine may install anything. No desktop state is sent.
use cerebro_core::{
    Result,
    process::{pipe, sha256},
    read_json,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const PACKAGE: &str = "Reopen a Linux Agent Chat bundle with both host tools included.";
const HOST: &str = "Check the Herdr connection and both commands on the selected machine.";
const CONFLICT: &str = "An existing host tool or link conflicts. Check the host's installation.";
const PLATFORM: &str =
    "This host cannot run the Linux x86-64 bundle. Build both tools on the host.";
const SCRIPT: &str = include_str!("install-agent.sh");

pub(super) fn valid(machine: &str) -> bool {
    !machine.is_empty()
        && machine.len() <= 100
        && !machine.starts_with('-')
        && !matches!(machine, "." | "..")
        && machine
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn remote(machine: &str, seconds: &str) -> Result<Command> {
    if !valid(machine) {
        return Err(HOST);
    }
    let mut cmd = cerebro_core::terminal::command()?;
    cmd.args(["exec", "--on", machine, "--timeout", seconds]);
    Ok(cmd)
}

pub(super) fn missing(machine: &str) -> bool {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return false;
    }
    let Ok(mut cmd) = remote(machine, "3") else {
        return false;
    };
    cmd.args([
        "--",
        "sh",
        "-c",
        "if ! command -v chat-observer >/dev/null; then echo missing; fi",
    ]);
    pipe(cmd, &[]).is_ok_and(|out| out == b"missing\n")
}

// In a standalone mod the two binaries sit beside reader. The full app
// copies itself into the profile and records the active bundle's launcher.
pub(super) fn tools(exe: &Path) -> Result<PathBuf> {
    let dir = exe.parent().ok_or(PACKAGE)?;
    if exe.ends_with("reader") || exe.ends_with("reader.exe") {
        return Ok(dir.to_owned());
    }
    if exe.ends_with("helper") || exe.ends_with("helper.exe") {
        let launcher: PathBuf = read_json(&dir.join("launcher.json")).map_err(|_| PACKAGE)?;
        if !launcher.is_absolute() || !launcher.ends_with(cerebro_core::package_entry()) {
            return Err(PACKAGE);
        }
        return Ok(launcher.with_file_name("bin"));
    }
    Ok(dir.join("bin"))
}

fn binary(dir: &Path, tool: &str) -> Result<Vec<u8>> {
    let path = dir.join(tool);
    let meta = fs::symlink_metadata(&path).map_err(|_| PACKAGE)?;
    if !meta.is_file() || !(64..=8 * 1024 * 1024).contains(&meta.len()) {
        return Err(PACKAGE);
    }
    let bytes = fs::read(&path).map_err(|_| PACKAGE)?;
    if !bytes.starts_with(b"\x7fELF") {
        return Err(PACKAGE);
    }
    Ok(bytes)
}

pub(super) fn install(machine: &str) -> Result<Value> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("Install the two Agent Chat tools on the agent host.");
    }
    let mut cmd = remote(machine, "25")?;
    let dir = tools(&std::env::current_exe().map_err(|_| PACKAGE)?)?;
    let mut data = binary(&dir, "chat-observer")?;
    let branch = binary(&dir, "chat-branch")?;
    cmd.args([
        "--stdin",
        "--",
        "sh",
        "-c",
        SCRIPT,
        "agent-setup",
        &data.len().to_string(),
        &sha256(&data)?,
        &sha256(&branch)?,
        env!("CARGO_PKG_VERSION"),
    ]);
    data.extend_from_slice(&branch);
    match pipe(cmd, &data).map_err(|_| HOST)?.as_slice() {
        b"ready\n" => Ok(json!({"ready":true})),
        b"platform\n" => Err(PLATFORM),
        b"utilities\n" => Err("Automatic setup needs GNU coreutils on the agent host."),
        b"path\n" => Err("Add ~/.local/bin to the remote Herdr Core's PATH, then retry."),
        b"transfer\n" => Err("Host tool transfer was incomplete. No tools installed."),
        b"conflict\n" => Err(CONFLICT),
        _ => Err(HOST),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_an_explicit_remote_name() {
        for bad in [
            "",
            "-i",
            "..",
            ".",
            "foo bar",
            "a/b",
            "$HOME",
            "test;echo",
            "a\nb",
        ] {
            assert!(!valid(bad));
            assert!(remote(bad, "3").is_err());
        }
        assert!(valid("linux-work.2"));
        assert!(!valid(&"a".repeat(101)));
    }
    #[test]
    fn package_roots() -> Result<()> {
        assert_eq!(
            tools(Path::new("/bundle/cerebro"))?,
            Path::new("/bundle/bin")
        );
        assert_eq!(
            tools(Path::new("/mods/agent/reader"))?,
            Path::new("/mods/agent")
        );
        Ok(())
    }
}
