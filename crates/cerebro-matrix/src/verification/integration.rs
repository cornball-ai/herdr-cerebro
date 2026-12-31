// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Disposable, loopback-only Synapse. Generate a fresh security user for each run.
use super::*;
use matrix_sdk::{config::SyncSettings, reqwest::Certificate};
use std::{path::Path, time::Duration};
use twayblade_core::security::VerificationPhase;

async fn login(root: &Path, fixture: &Value) -> Result<Client> {
    const URL: &str = "https://127.0.0.1:18448";
    assert_eq!(fixture["homeserver"], URL);
    let cert = std::fs::read(root.join("ca.crt")).map_err(|_| "fixture CA")?;
    let client = Client::builder()
        .homeserver_url(URL)
        .with_encryption_settings(matrix_sdk::encryption::EncryptionSettings {
            backup_download_strategy:
                matrix_sdk::encryption::BackupDownloadStrategy::AfterDecryptionFailure,
            ..Default::default()
        })
        .add_root_certificates(vec![Certificate::from_pem(&cert).map_err(|_| "test CA")?])
        .build()
        .await
        .map_err(|_| "test client")?;
    client
        .matrix_auth()
        .login_username(
            fixture["security_username"].as_str().ok_or("username")?,
            fixture["security_password"].as_str().ok_or("password")?,
        )
        .await
        .map_err(|_| "fixture login")?;
    Ok(client)
}

async fn wait(security: &Security, predicate: impl Fn(&VerificationPhase) -> bool) -> Result<()> {
    let mut rx = security.subscribe();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if rx
                .borrow_and_update()
                .verification
                .as_ref()
                .is_some_and(|v| predicate(&v.phase))
            {
                return Ok(());
            }
            rx.changed().await.map_err(|_| "verification ended")?;
        }
    })
    .await
    .map_err(|_| "verification timeout")?
}

fn sync(client: &Client) -> tokio::task::JoinHandle<()> {
    let client = client.clone();
    tokio::spawn(async move {
        while client
            .sync_once(SyncSettings::default().timeout(Duration::from_secs(2)))
            .await
            .is_ok()
        {}
    })
}

#[tokio::test]
#[ignore = "requires CEREBRO_TEST_SYNAPSE with a fresh isolated Synapse security user"]
async fn incoming_self_verification() -> Result<()> {
    let dir = std::env::var_os("CEREBRO_TEST_SYNAPSE").ok_or("missing fixture")?;
    let root = Path::new(&dir);
    let fixture = serde_json::from_slice(
        &std::fs::read(root.join("fixture.json")).map_err(|_| "read fixture")?,
    )
    .map_err(|_| "fixture JSON")?;
    let desktop = login(root, &fixture).await?;
    let mut incoming = Incoming::new(&desktop);
    desktop
        .sync_once(Default::default())
        .await
        .map_err(|_| "initial sync")?;
    let desktop_task = sync(&desktop);
    incoming
        .security
        .setup_backup()
        .await
        .map_err(|_| "test identity")?;
    let mobile = login(root, &fixture).await?;
    let phone = Security::listen(mobile.clone());
    mobile
        .sync_once(Default::default())
        .await
        .map_err(|_| "phone sync")?;
    let mobile_task = sync(&mobile);
    phone
        .request_self_verification()
        .await
        .map_err(|_| "request")?;
    wait(&incoming.security, |p| *p == VerificationPhase::Requested).await?;
    let token = incoming.pending().ok_or("no desktop notification")?;
    assert_eq!(incoming.notification(), Some((token, true)));
    let data = incoming.status(&desktop);
    assert_eq!(data["verification"]["phase"], "request");
    assert_eq!(data["verification"]["device"], json!(mobile.device_id()));
    assert_eq!(data["verification"]["token"], json!(token));
    assert!(
        incoming
            .respond(&json!({"choice":"match","token":token}))
            .await
            .is_err()
    );
    incoming
        .respond(&json!({"choice":"accept","token":token}))
        .await?;
    wait(&incoming.security, |p| {
        matches!(p, VerificationPhase::Emojis(_))
    })
    .await?;
    wait(&phone, |p| matches!(p, VerificationPhase::Emojis(_))).await?;
    let compare = incoming.status(&desktop);
    assert!(matches!(incoming.notification(), Some((_, false))));
    let symbols = compare["verification"]["emoji"]
        .as_array()
        .ok_or("no symbols")?;
    assert_eq!(symbols.len(), 7);
    let phase = phone
        .subscribe()
        .borrow()
        .verification
        .clone()
        .ok_or("no phone request")?
        .phase;
    let VerificationPhase::Emojis(expected) = phase else {
        return Err("phone not comparing");
    };
    assert_eq!(json!(symbols), json!(expected));
    assert!(
        incoming
            .respond(&json!({"choice":"match","token":token}))
            .await
            .is_err()
    );
    incoming
        .respond(&json!({"choice":"match","token":compare["verification"]["token"]}))
        .await?;
    phone
        .confirm_verification()
        .await
        .map_err(|_| "phone confirmation")?;
    wait(&incoming.security, |p| *p == VerificationPhase::Done).await?;
    wait(&phone, |p| *p == VerificationPhase::Done).await?;
    assert!(incoming.pending().is_none());
    assert_eq!(incoming.status(&desktop)["verification"]["phase"], "done");
    desktop_task.abort();
    mobile_task.abort();
    Ok(())
}

#[tokio::test]
#[ignore = "requires CEREBRO_TEST_SYNAPSE with a fresh isolated Synapse security user"]
async fn request_from_new_desktop() -> Result<()> {
    use matrix_sdk::ruma::{
        api::client::room::create_room,
        events::{
            InitialStateEvent,
            room::{encryption::RoomEncryptionEventContent, message::RoomMessageEventContent},
        },
        serde::Raw,
    };
    let dir = std::env::var_os("CEREBRO_TEST_SYNAPSE").ok_or("missing fixture")?;
    let root = Path::new(&dir);
    let fixture =
        serde_json::from_slice(&std::fs::read(root.join("fixture.json")).map_err(|_| "fixture")?)
            .map_err(|_| "fixture JSON")?;
    let mobile = login(root, &fixture).await?;
    let phone = Security::listen(mobile.clone());
    mobile
        .sync_once(Default::default())
        .await
        .map_err(|_| "initial phone sync")?;
    let phone_task = sync(&mobile);
    phone.setup_backup().await.map_err(|_| "test identity")?;
    let mut request = create_room::v3::Request::new();
    let encryption = InitialStateEvent::new(
        Default::default(),
        RoomEncryptionEventContent::with_recommended_defaults(),
    );
    request.initial_state = vec![Raw::new(&encryption).map_err(|_| "room state")?.cast()];
    let source = mobile
        .create_room(request)
        .await
        .map_err(|_| "create room")?;
    let sample = "Synthetic earlier message";
    let event = source
        .send(RoomMessageEventContent::text_plain(sample))
        .await
        .map_err(|_| "encrypted send")?
        .response
        .event_id;
    tokio::time::timeout(Duration::from_secs(20), async {
        mobile.encryption().backups().wait_for_steady_state().await
    })
    .await
    .map_err(|_| "backup timeout")?
    .map_err(|_| "key upload")?;
    let client = login(root, &fixture).await?;
    let desktop = Incoming::new(&client);
    let security = desktop.security.clone();
    let initial = client
        .sync_once(Default::default())
        .await
        .map_err(|_| "initial desktop sync")?;
    let room = client.get_room(source.room_id()).ok_or("missing room")?;
    let locked = room.event(&event, None).await.map_err(|_| "first read")?;
    let raw: Value = serde_json::from_str(locked.raw().json().get()).map_err(|_| "event")?;
    assert_eq!(raw["type"], "m.room.encrypted");
    let profile = crate::app_home()?.join("private-room");
    assert!(profile.starts_with(root) && !profile.exists());
    std::fs::create_dir_all(&profile).map_err(|_| "test profile")?;
    let slot = Uuid::new_v4();
    crate::save(
        &profile.join(format!("{slot}.binding")),
        &json!({
            "room":room.room_id(),"slot":slot,"key":slot,"owner":client.user_id(),
            "peer":"","encrypted":true,"label":"Test room"
        }),
    )?;
    crate::save(
        &profile.join(format!("{slot}.space")),
        &json!({"space":"test","tab":"chat"}),
    )?;
    let mut live = crate::history::Live::start(
        crate::auth::Desktop {
            client,
            slot,
            verification: desktop,
        },
        initial,
    )?;
    live.track_keys().await;
    let state = |rev: &str| json!({"args":["state","test","chat",rev]});
    let first = live.request(&state(""), &mut None).await?;
    assert!(
        first["items"]
            .as_array()
            .ok_or("locked history")?
            .iter()
            .any(|row| row["event"] == event.as_str() && row["locked"] == true)
    );
    let mut rev = first["rev"].as_str().ok_or("revision")?.to_owned();
    let mut body = live.verification(&Value::Null).await?;
    assert_eq!(body["trusted"], false);
    body["choice"] = json!("start");
    let mut other = body.clone();
    other["localDevice"] = json!(mobile.device_id());
    assert!(live.verification(&other).await.is_err());
    assert!(live.verification(&body).await?["verification"]["token"].is_string());
    wait(&phone, |phase| *phase == VerificationPhase::Requested).await?;
    phone
        .accept_verification()
        .await
        .map_err(|_| "accept on phone")?;
    wait(&security, |phase| {
        matches!(phase, VerificationPhase::Emojis(_))
    })
    .await?;
    wait(&phone, |phase| {
        matches!(phase, VerificationPhase::Emojis(_))
    })
    .await?;
    let compare = live.verification(&Value::Null).await?;
    let VerificationPhase::Emojis(expected) = phone
        .subscribe()
        .borrow()
        .verification
        .clone()
        .ok_or("no verification")?
        .phase
    else {
        return Err("no phone emoji");
    };
    assert_eq!(compare["verification"]["emoji"], json!(expected));
    live.verification(&json!({"choice":"match","token":compare["verification"]["token"]}))
        .await?;
    phone
        .confirm_verification()
        .await
        .map_err(|_| "confirm phone")?;
    wait(&security, |phase| *phase == VerificationPhase::Done).await?;
    wait(&phone, |phase| *phase == VerificationPhase::Done).await?;
    // Completing SAS and syncing the resulting device signature are separate.
    tokio::time::timeout(Duration::from_secs(15), async {
        while live.verification(&Value::Null).await?["trusted"] != true {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Result::Ok(())
    })
    .await
    .map_err(|_| "device signature did not sync")??;
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            let update = live.request(&state(&rev), &mut None).await?;
            if let Some(rows) = update["items"].as_array() {
                rev = update["rev"].as_str().ok_or("revision")?.to_owned();
                if rows.iter().any(|row| {
                    row["event"] == event.as_str()
                        && row["locked"] == false
                        && row["text"] == sample
                }) {
                    return Result::Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| "old message did not unlock")??;
    phone_task.abort();
    Ok(())
}
