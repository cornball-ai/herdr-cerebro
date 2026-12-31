// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Control the stock Herdr App using its command line.
use crate::Result;
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

pub const APP: &str =
    "Could not start Herdr App. Check the installation or run ./open for details.";
pub const MOD: &str = "Herdr could not load Chat. Close the window and run ./cerebro again.";

pub struct App<'a>(pub &'a Path);
impl App<'_> {
    pub fn run(&self, args: &[&str]) -> Result<Value> {
        self.run_until(args, Instant::now() + Duration::from_secs(5))
    }

    fn run_until(&self, args: &[&str], deadline: Instant) -> Result<Value> {
        let mut cmd = Command::new(self.0);
        if let Some(home) = crate::gallery_home()? {
            cmd.env("HERDR_APP_HOME", home);
        }
        cmd.args(args);
        let (ok, response) =
            crate::process::output(cmd, &[], 16 * 1024 * 1024, deadline, || Ok(()))
                .map_err(|_| APP)?;
        let data: Value = serde_json::from_slice(&response).map_err(|_| APP)?;
        if data["error"]
            .as_str()
            .is_some_and(|s| s.starts_with("no mod "))
        {
            return Err(MOD);
        }
        if !ok || !data["error"].is_null() {
            return Err(APP);
        }
        Ok(data)
    }

    pub fn start(&self) -> Result<Vec<Value>> {
        let status_deadline = Instant::now() + Duration::from_secs(5);
        if self.run_until(&["status"], status_deadline).is_err() {
            // A busy instance can miss the deadline. Avoid launching a second one.
            // A Gallery helper only controls its existing stock window.
            if crate::gallery_home()?.is_some() || Instant::now() >= status_deadline {
                return Err(APP);
            }
            let _window = Command::new(self.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| APP)?;
        }
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            if let Ok(list) = self.run_until(&["ls"], deadline)
                && let Some(rows) = list["spaces"].as_array()
            {
                return Ok(rows.clone());
            }
            sleep(Duration::from_millis(200));
        }
        Err(APP)
    }

    pub fn command(&self, name: &str, args: Value) -> Result<Value> {
        self.run(&["do", name, &args.to_string()])
    }
}

#[cfg(unix)]
#[test]
fn startup_can_retry_a_missing_mod_even_on_nonzero_exit() {
    let app = App(Path::new("/bin/sh"));
    assert_eq!(
        app.run(&["-c", r#"echo '{"error":"no mod chat"}'; exit 1"#]),
        Err(MOD)
    );
}

#[cfg(unix)]
#[test]
fn herdr_deadline_bounds_a_stalled_command() {
    let start = Instant::now();
    let app = App(Path::new("/bin/sleep"));
    assert_eq!(
        app.run_until(&["10"], start + Duration::from_millis(80)),
        Err(APP)
    );
    assert!(start.elapsed() < Duration::from_secs(2));
}
