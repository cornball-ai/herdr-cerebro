// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Result, read_json};
use directories::ProjectDirs;
use matrix_sdk::{
    AuthSession, Client, ThreadingSupport,
    authentication::{
        matrix::MatrixSession,
        oauth::{ClientId, OAuthSession, UserSession},
    },
    config::SyncSettings,
    ruma::presence::PresenceState,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs::File, path::PathBuf, time::Duration};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const BUSY: &str = "The original Cerebro window is using this device. Quit that window without signing out, then retry.";
pub(crate) const MISSING: &str = "Open Matrix settings to add an account on this computer.";
const BAD: &str =
    "Could not open the existing Matrix store. Your saved account has not been replaced.";
const LOCKED: &str = "Unlock your desktop keyring and try again.";
const OFFLINE: &str = "Matrix sync failed. Check your connection. Cerebro will retry.";
const RENEW: &str = "Matrix could not renew this session. Keep your other devices signed in and check this session in Element.";
const EXPIRED: &str = "The server rejected this Matrix session. Check its status in Element. Keep your other devices signed in.";

pub(crate) fn session_error(message: &str) -> bool {
    matches!(message, EXPIRED | RENEW)
}

pub(crate) fn retry_after(message: &str, usual: u64) -> Duration {
    Duration::from_secs(match message {
        EXPIRED => 300,
        RENEW => 60,
        _ => usual,
    })
}

pub(crate) fn sync_issue(error: &matrix_sdk::Error) -> &'static str {
    use matrix_sdk::{HttpError, RefreshTokenError, ruma::api::error::ErrorKind};
    if matches!(
        error.client_api_error_kind(),
        Some(ErrorKind::UnknownToken(_))
    ) {
        return EXPIRED;
    }
    if let matrix_sdk::Error::Http(e) = error {
        match e.as_ref() {
            HttpError::RefreshToken(RefreshTokenError::RefreshTokenRequired) => return EXPIRED,
            HttpError::RefreshToken(_) => return RENEW,
            HttpError::Reqwest(r) if r.is_timeout() => return "Matrix sync timed out. Retrying…",
            HttpError::Reqwest(r) if r.is_connect() => {
                return "Cannot connect to this Matrix server. Retrying…";
            }
            _ => {}
        }
    }
    match error {
        matrix_sdk::Error::BadCryptoStoreState
        | matrix_sdk::Error::CryptoStoreError(_)
        | matrix_sdk::Error::StateStore(_) => {
            "Matrix couldn’t sync the local store. Keep this device signed in and restart Cerebro."
        }
        _ => match error.as_client_api_error().map(|e| e.status_code.as_u16()) {
            Some(401) => EXPIRED,
            Some(403) => {
                "Matrix denied this device permission to sync. Check the session in Element."
            }
            Some(429) => "This Matrix server is limiting requests. Retrying…",
            Some(500..=599) => "This Matrix server is having trouble. Retrying…",
            _ => OFFLINE,
        },
    }
}
// Same application namespace and account slot as crates/launcher and twayblade-core.
pub const SCOPE: &str = "1ee8712d-9619-4213-952f-afcff701fe8b";
pub fn scope() -> &'static str {
    if let Some(root) = std::env::var_os("CEREBRO_DEVELOPMENT").map(PathBuf::from)
        && root.is_absolute()
        && std::env::var_os("XDG_DATA_HOME").as_deref() == Some(root.join("data").as_os_str())
        && std::env::var_os("HOME").as_deref() == Some(root.join("home").as_os_str())
    {
        "7014e295-ef80-4273-9b3d-463de639f4a0"
    } else {
        SCOPE
    }
}

#[derive(Deserialize)]
struct Index {
    version: u32,
    active: Option<Uuid>,
    accounts: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    store_id: Uuid,
    user_id: String,
    homeserver: String,
    #[serde(default)]
    pending: bool,
    #[serde(default)]
    missing: bool,
}

impl Index {
    fn active(self) -> Result<Entry> {
        if self.version != 1 {
            return Err(BAD);
        }
        let mut ready = self
            .accounts
            .into_iter()
            .filter(|e| !e.pending && !e.missing);
        if let Some(id) = self.active {
            return ready.find(|e| e.store_id == id).ok_or(MISSING);
        }
        let first = ready.next().ok_or(MISSING)?;
        if ready.next().is_some() {
            return Err("Choose an account in Matrix settings.");
        }
        Ok(first)
    }
}

#[derive(Deserialize)]
struct OAuth {
    client_id: String,
    user: UserSession,
}

#[derive(Deserialize)]
struct Saved {
    store_id: Uuid,
    #[serde(default)]
    generation: Uuid,
    homeserver: String,
    passphrase: String,
    session: Option<MatrixSession>,
    oauth: Option<OAuth>,
}

pub struct Desktop {
    pub client: Client,
    pub slot: Uuid,
    pub verification: crate::verification::Incoming,
}

pub fn base() -> Result<PathBuf> {
    ProjectDirs::from("ai", "cornball", "Cerebro Rust Preview")
        .map(|dirs| dirs.data_local_dir().to_owned())
        .ok_or(MISSING)
}

pub fn acquire() -> Result<File> {
    let dir = base()?;
    crate::ensure(&dir)?;
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("instance.lock"))
        .map_err(|_| MISSING)?;
    lock.try_lock().map_err(|_| BUSY)?;
    Ok(lock)
}

struct Credentials {
    session: AuthSession,
    phrase: Zeroizing<String>,
    path: PathBuf,
    generation: Uuid,
}

fn credentials(entry: &Entry) -> Result<Credentials> {
    let dir = base()?;
    let name = format!("session-{}", entry.store_id);
    let secret = Zeroizing::new(
        keyring::Entry::new(&format!("twayblade.herdr.{}", scope()), &name)
            .map_err(|_| LOCKED)?
            .get_password()
            .map_err(|_| LOCKED)?,
    );
    let mut saved: Saved = serde_json::from_str(&secret).map_err(|_| BAD)?;
    drop(secret);
    let phrase = Zeroizing::new(std::mem::take(&mut saved.passphrase));
    let host = saved.homeserver.trim_end_matches('/');
    if !host.starts_with("https://")
        || saved.store_id != entry.store_id
        || phrase.is_empty()
        || entry.homeserver.trim_end_matches('/') != host
    {
        return Err(BAD);
    }
    let session = match (saved.session, saved.oauth) {
        (Some(s), None) if s.meta.user_id.as_str() == entry.user_id => AuthSession::Matrix(s),
        (None, Some(s)) if s.user.meta.user_id.as_str() == entry.user_id => {
            AuthSession::OAuth(Box::new(OAuthSession {
                client_id: ClientId::new(s.client_id),
                user: s.user,
            }))
        }
        _ => return Err(BAD),
    };
    let path = dir.join("sessions").join(entry.store_id.to_string());
    for file in ["matrix-sdk-crypto.sqlite3", "matrix-sdk-state.sqlite3"] {
        if !path
            .join(file)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err(BAD);
        }
    }
    Ok(Credentials {
        session,
        phrase,
        path,
        generation: saved.generation,
    })
}

fn selection() -> Result<PathBuf> {
    Ok(crate::app_home()?.join("private-room/active.json"))
}

fn index() -> Result<Index> {
    let path = base()?.join("accounts.json");
    if !path.try_exists().map_err(|_| BAD)? {
        return Ok(Index {
            version: 1,
            active: None,
            accounts: vec![],
        });
    }
    let mut data: Index = read_json(&path).map_err(|_| BAD)?;
    let pin = selection()?;
    if pin.try_exists().map_err(|_| BAD)? {
        data.active = Some(read_json(&pin)?);
    }
    if data.version != 1 {
        return Err(BAD);
    }
    Ok(data)
}

pub fn accounts() -> Result<Value> {
    let index = index()?;
    let entries: Vec<_> = index
        .accounts
        .iter()
        .filter(|e| !e.pending && !e.missing)
        .map(|e| json!({"id":e.store_id,"user":e.user_id,"server":e.homeserver}))
        .collect();
    Ok(json!({"accounts":entries,"active":index.active().ok().map(|e|e.store_id)}))
}

// Core writes its own default during login. Keep the desktop selection
// independent even if the process stops before login has returned.
pub fn select(id: Uuid, verify: bool) -> Result<()> {
    let mut idx = index()?;
    idx.active = Some(id);
    let entry = idx.active()?;
    if verify {
        credentials(&entry)?;
    }
    crate::save(&selection()?, &id)
}

pub fn slots() -> Result<(Option<Uuid>, Vec<Uuid>)> {
    let idx = index()?;
    let ids = idx
        .accounts
        .iter()
        .filter(|a| !a.pending && !a.missing)
        .map(|a| a.store_id)
        .collect();
    Ok((idx.active().ok().map(|a| a.store_id), ids))
}

pub async fn connect(slot: Uuid) -> Result<(Desktop, matrix_sdk::sync::SyncResponse)> {
    let mut idx = index()?;
    idx.active = Some(slot);
    let entry = idx.active()?;
    let record = credentials(&entry)?;
    restore_reader(&entry, record, Client::builder()).await
}

async fn restore_reader(
    entry: &Entry,
    record: Credentials,
    builder: matrix_sdk::ClientBuilder,
) -> Result<(Desktop, matrix_sdk::sync::SyncResponse)> {
    let Credentials {
        session,
        phrase,
        path,
        generation,
    } = record;
    let host = entry.homeserver.trim_end_matches('/');
    // Reuse this device and its encrypted store. The account lock is held
    // throughout the worker's lifetime. Never flush another app's outbox.
    let client = builder
        .homeserver_url(host)
        .handle_refresh_tokens()
        .with_encryption_settings(matrix_sdk::encryption::EncryptionSettings {
            backup_download_strategy:
                matrix_sdk::encryption::BackupDownloadStrategy::AfterDecryptionFailure,
            ..Default::default()
        })
        .with_threading_support(ThreadingSupport::Enabled {
            with_subscriptions: false,
        })
        .sqlite_store(&path, Some(&phrase))
        .build()
        .await
        .map_err(|_| BAD)?;
    client.send_queue().set_enabled(false).await;
    twayblade_core::auth::bind_reader_session(
        &client,
        entry.store_id,
        generation,
        Uuid::parse_str(scope()).map_err(|_| BAD)?,
    )
    .map_err(|_| LOCKED)?;
    client.restore_session(session).await.map_err(|_| BAD)?;
    if client.user_id().map(|u| u.as_str()) != Some(&entry.user_id) {
        return Err(BAD);
    }
    let verification = crate::verification::Incoming::new(&client);
    let initial = client
        .sync_once(
            SyncSettings::default()
                .set_presence(PresenceState::Offline)
                .timeout(Duration::from_millis(600)),
        )
        .await
        .map_err(|e| sync_issue(&e))?;
    Ok((
        Desktop {
            verification,
            client,
            slot: entry.store_id,
        },
        initial,
    ))
}

#[cfg(test)]
mod integration;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_sessions_back_off_longer_than_a_network_failure() {
        let err = matrix_sdk::Error::Http(Box::new(matrix_sdk::HttpError::RefreshToken(
            matrix_sdk::RefreshTokenError::RefreshTokenRequired,
        )));
        assert_eq!(sync_issue(&err), EXPIRED);
        assert!(session_error(EXPIRED) && session_error(RENEW));
        assert!(!session_error(OFFLINE));
        for normal in [4, 30] {
            assert!(retry_after(EXPIRED, normal) > retry_after(RENEW, normal));
            assert!(retry_after(RENEW, normal) > retry_after(OFFLINE, normal));
            assert_eq!(retry_after(OFFLINE, normal), Duration::from_secs(normal));
        }
    }
    #[test]
    fn selection_does_not_fall_back_to_another_account() -> Result<()> {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut source = json!({"version":1,"active":b,"accounts":[
          {"store_id":a,"user_id":"@a:one.invalid","homeserver":"https://one.invalid"},
          {"store_id":b,"user_id":"@b:two.invalid","homeserver":"https://two.invalid"}]});
        let choose = |data: Value| {
            serde_json::from_value::<Index>(data)
                .map_err(|_| BAD)?
                .active()
        };
        assert_eq!(choose(source.clone())?.store_id, b);
        for flag in ["pending", "missing"] {
            let mut bad = source.clone();
            bad["accounts"][1][flag] = json!(true);
            assert!(choose(bad).is_err());
        }
        source["active"] = json!(Uuid::new_v4());
        assert!(choose(source).is_err());
        Ok(())
    }
}
