// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Account management shares the Matrix worker's instance lock. The mod
//! only sees public login methods, account names and local preferences.
use crate::{IO, Result, app_home, auth, read_json, save};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tokio::{sync::watch, task::JoinHandle};
use twayblade_core::auth::{AuthError, OAuthLogin, SsoLogin};
use uuid::Uuid;
const INVALID: &str = "Refresh Matrix settings and try again.";
const LOGIN: &str = "Sign-in failed. Check the server and try again.";
fn prefs(id: Uuid) -> Result<PathBuf> {
    Ok(app_home()?
        .join("private-room")
        .join(format!("links-{id}.json")))
}

pub fn previews(id: Uuid) -> Result<String> {
    let path = prefs(id)?;
    if !path.try_exists().map_err(|_| IO)? {
        return Ok("public".into());
    }
    read_json(&path)
}

fn signin_error(err: AuthError) -> &'static str {
    match err {
        AuthError::DuplicateAccount => "That account is already saved. Select it in Accounts.",
        AuthError::Cancelled => "Sign-in cancelled.",
        AuthError::Timeout => "Sign-in expired. Try again.",
        AuthError::Storage | AuthError::CredentialDenied => {
            "Unlock the desktop keyring before signing in."
        }
        _ => LOGIN,
    }
}

fn open(url: &str) -> Result<()> {
    if !matrix_sdk::reqwest::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.username().is_empty() && u.password().is_none())
    {
        return Err(LOGIN);
    }
    let mut child = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not open your browser.")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

async fn login(
    server: String,
    method: String,
    cancel: watch::Receiver<bool>,
) -> Result<(String, String)> {
    let account = match method.as_str() {
        "oauth" => {
            let login = OAuthLogin::begin(server).await.map_err(signin_error)?;
            if let Err(error) = open(login.browser_url()) {
                let (_, closed) = watch::channel(true);
                let _ = login.finish(closed).await;
                return Err(error);
            }
            login.finish(cancel).await.map_err(signin_error)?
        }
        "sso" => {
            let login = SsoLogin::begin(server, None).await.map_err(signin_error)?;
            if let Err(error) = open(login.browser_url()) {
                let (_, closed) = watch::channel(true);
                let _ = login.finish(closed).await;
                return Err(error);
            }
            login.finish(cancel).await.map_err(signin_error)?
        }
        _ => return Err(INVALID),
    };
    Ok((account.user_id(), account.id()))
}

struct Pending {
    cancel: watch::Sender<bool>,
    task: JoinHandle<Result<(String, String)>>,
}

#[derive(Default)]
pub struct Manager {
    pending: Option<Pending>,
    discovery: Option<(Value, Instant)>,
}

fn active(data: &Value) -> Option<Uuid> {
    Uuid::parse_str(data["active"].as_str()?).ok()
}

impl Manager {
    // Waiting for a browser choice is idle, not a running sign-in.
    // Keep the discovery across slow polls without blocking other accounts.
    pub fn awaiting_login(&self, now: Instant) -> bool {
        self.discovery.as_ref().is_some_and(|(_, found)| {
            now.saturating_duration_since(*found) < Duration::from_secs(120)
        })
    }

    pub fn busy(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| !p.task.is_finished())
    }

    pub async fn request(&mut self, action: &str, body: &Value) -> Result<Value> {
        let mut result = auth::accounts()?;
        let mut message = String::new();
        if action == "cancel"
            && let Some(p) = &self.pending
        {
            p.cancel.send_replace(true);
        }
        if self.busy() && !matches!(action, "list" | "cancel") {
            return Err("Finish signing in before changing accounts.");
        }
        if !self.busy()
            && let Some(p) = self.pending.take()
        {
            let outcome = p.task.await.map_err(|_| LOGIN)?;
            result = auth::accounts()?;
            message = match outcome {
                Ok((name, slot)) => {
                    result["addedSlot"] = json!(slot);
                    format!("Added {name}.")
                }
                Err(err) => err.to_owned(),
            };
        }
        let current = active(&result);
        match action {
            "list" => {}
            "cancel" => self.discovery = None,
            "switch" => {
                let id = body["id"]
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .ok_or(INVALID)?;
                if body["active"] != result["active"] || current == Some(id) {
                    return Err(INVALID);
                }
                auth::select(id, true)?;
                return Ok(json!({"switched":true}));
            }
            "links" => {
                let id = current.ok_or(INVALID)?;
                if body["active"] != result["active"] {
                    return Err(INVALID);
                }
                let mode = body["mode"]
                    .as_str()
                    .filter(|m| matches!(*m, "off" | "local" | "public" | "all"))
                    .ok_or(INVALID)?;
                save(&prefs(id)?, &mode)?;
            }
            "discover" => {
                self.discovery = None;
                let input = body["server"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 512)
                    .ok_or(INVALID)?;
                let info = twayblade_core::discover_login(input)
                    .await
                    .map_err(|_| "No Matrix sign-in found. Check the server name or HTTPS URL.")?;
                let found = json!({"server":info.homeserver,"oauth":info.oauth_metadata_available,"sso":info.sso,
                    "password":info.legacy_flows.unwrap_or_default().iter().any(|x|x=="m.login.password")});
                self.discovery = Some((found.clone(), Instant::now()));
                result["found"] = found;
            }
            "login" => {
                let (found, _) = self.discovery.take().ok_or(INVALID)?;
                let method = body["method"]
                    .as_str()
                    .filter(|s| matches!(*s, "oauth" | "sso"))
                    .ok_or(INVALID)?;
                if found["server"] != body["server"] || found[method] != true {
                    return Err(INVALID);
                }
                let server = found["server"].as_str().ok_or(INVALID)?.to_owned();
                if let Some(id) = current {
                    auth::select(id, false)?;
                } else if result["accounts"]
                    .as_array()
                    .is_some_and(|entries| !entries.is_empty())
                {
                    return Err("Select a saved account before adding another.");
                }
                let (tx, rx) = watch::channel(false);
                self.pending = Some(Pending {
                    cancel: tx,
                    task: tokio::spawn(login(server, method.into(), rx)),
                });
            }
            _ => return Err(INVALID),
        }
        result["pending"] = json!(self.pending.is_some());
        result["message"] = json!(message);
        result["mode"] = json!(current.map(previews).transpose()?);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_spans_the_idle_timeout_without_blocking_login() {
        let now = Instant::now();
        let mut manager = Manager::default();
        assert!(!manager.awaiting_login(now));
        manager.discovery = Some((json!({}), now));
        assert!(!manager.busy());
        assert!(manager.awaiting_login(now + Duration::from_secs(29)));
        assert!(!manager.awaiting_login(now + Duration::from_secs(120)));
        manager.discovery = None;
        assert!(!manager.awaiting_login(now));
    }
}
