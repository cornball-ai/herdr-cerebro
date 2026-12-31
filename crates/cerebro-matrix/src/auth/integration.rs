// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Loopback Synapse, 5 s refreshable lifetime, disposable Secret Service and home.
use super::*;
use matrix_sdk::reqwest::{self, Certificate};
use std::{env, fs};

const URL: &str = "https://127.0.0.1:18448";

#[tokio::test]
#[ignore = "requires disposable Synapse, a fresh security user and isolated development keyring"]
async fn renews_expired_session_across_restarts() -> Result<()> {
    let root = PathBuf::from(env::var_os("CEREBRO_TEST_SYNAPSE").ok_or("fixture")?);
    assert!(root.is_absolute() && base()?.starts_with(&root));
    assert_ne!(scope(), SCOPE);
    assert_eq!(env::var("CEREBRO_RUST_PREVIEW").as_deref(), Ok("1"));
    let preview = twayblade_core::auth::lock_instance().map_err(|_| "preview lock")?;
    assert!(matches!(acquire(), Err(BUSY)));
    drop(preview);
    let _reader = acquire()?;
    assert!(matches!(
        twayblade_core::auth::lock_instance(),
        Err(twayblade_core::auth::AuthError::AlreadyRunning)
    ));
    assert_eq!(env::var("TWAYBLADE_HERDR_KEYRING").as_deref(), Ok(scope()));
    assert_eq!(env::var("TWAYBLADE_HERDR").as_deref(), Ok("1"));
    let fixture: Value =
        serde_json::from_slice(&fs::read(root.join("fixture.json")).map_err(|_| "fixture file")?)
            .map_err(|_| "fixture JSON")?;
    assert_eq!(fixture["homeserver"], URL);
    // Optionally exercise the SDK's OAuth refresh grant against a local
    // auth_metadata and token fixture backed by this same Synapse.
    let oauth = env::var("CEREBRO_TEST_OAUTH_REFRESH").as_deref() == Ok("1");
    let server = if oauth {
        "https://127.0.0.1:18449"
    } else {
        URL
    };
    let ca = Certificate::from_pem(&fs::read(root.join("ca.crt")).map_err(|_| "fixture CA")?)
        .map_err(|_| "fixture CA")?;
    let builder = || Client::builder().add_root_certificates(vec![ca.clone()]);
    let slot = Uuid::new_v4();
    let generation = Uuid::new_v4();
    let passphrase = Uuid::new_v4().to_string();
    let path = base()?.join("sessions").join(slot.to_string());
    fs::create_dir_all(&path).map_err(|_| "fixture path")?;
    let client = builder()
        .homeserver_url(URL)
        .sqlite_store(&path, Some(&passphrase))
        .build()
        .await
        .map_err(|_| "fixture client")?;
    client
        .matrix_auth()
        .login_username(
            fixture["security_username"].as_str().ok_or("username")?,
            fixture["security_password"].as_str().ok_or("password")?,
        )
        .request_refresh_token()
        .await
        .map_err(|_| "fixture login")?;
    let mut last = client.matrix_auth().session().ok_or("fixture session")?;
    assert!(last.tokens.refresh_token.is_some());
    let entry = Entry {
        store_id: slot,
        user_id: last.meta.user_id.to_string(),
        homeserver: server.into(),
        pending: false,
        missing: false,
    };
    let key = keyring::Entry::new(
        &format!("twayblade.herdr.{}", scope()),
        &format!("session-{slot}"),
    )
    .map_err(|_| "fixture keyring")?;
    let mut record = json!({"generation":generation,"store_id":slot,"homeserver":server,
        "passphrase":passphrase});
    if oauth {
        record["oauth"] = json!({"client_id":"test-desktop","user":last});
    } else {
        record["session"] = json!(last);
    }
    key.set_password(&record.to_string())
        .map_err(|_| "fixture save")?;
    drop(client);
    let http = reqwest::Client::builder()
        .add_root_certificate(ca.clone())
        .build()
        .map_err(|_| "fixture HTTP")?;
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_secs(6)).await;
        let status = http
            .get(format!("{URL}/_matrix/client/v3/account/whoami"))
            .bearer_auth(&last.tokens.access_token)
            .send()
            .await
            .map_err(|_| "expiry check")?
            .status();
        assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);
        let (desktop, _) = restore_reader(&entry, credentials(&entry)?, builder()).await?;
        assert_eq!(
            desktop.client.device_id(),
            Some(last.meta.device_id.as_ref())
        );
        let saved = credentials(&entry)?;
        assert_eq!(saved.generation, generation);
        let new = match saved.session {
            AuthSession::Matrix(session) if !oauth => session,
            AuthSession::OAuth(session)
                if oauth && session.client_id.as_str() == "test-desktop" =>
            {
                MatrixSession {
                    meta: session.user.meta,
                    tokens: session.user.tokens,
                }
            }
            _ => return Err("wrong session type"),
        };
        assert_eq!(last.meta, new.meta);
        assert!(last.tokens.access_token != new.tokens.access_token);
        assert!(last.tokens.refresh_token != new.tokens.refresh_token);
        assert!(new.tokens.refresh_token.is_some());
        last = new;
    }
    key.delete_credential().map_err(|_| "fixture cleanup")?;
    Ok(())
}
