// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Keep a real SQLite device and read an old Megolm message after the installer.
use super::{
    Client, MatrixSession, MatrixVersion, OWNER, ROOM, RoomId, TcpListener, Test, Value, json,
    reqwest, serve,
};
use matrix_sdk::ruma::{device_id, events::room::message::RoomMessageEventContent, user_id};
use matrix_sdk_crypto::{EncryptionSettings, OlmMachine, encrypt_room_key_export};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const SLOT: &str = "30000000-0000-4000-8000-000000000001";
const BODY: &str = "history before the upgrade";
const PASSPHRASE: &str = "disposable upgrade fixture";
type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

async fn reader(url: &str, dir: &Path) -> Fallible<Client> {
    let client = Client::builder()
        .http_client(reqwest::Client::builder().no_proxy().build()?)
        .homeserver_url(url)
        .server_versions([MatrixVersion::V1_11])
        .sqlite_store(dir, Some(PASSPHRASE))
        .build()
        .await?;
    let session: MatrixSession = serde_json::from_value(json!({
        "user_id":OWNER,"device_id":"READER","access_token":"local-fixture"
    }))?;
    client.restore_session(session).await?;
    Ok(client)
}

async fn seed(client: &Client, temp: &Path) -> Fallible<Value> {
    let sender = user_id!("@member:example.org");
    let room = RoomId::parse(ROOM)?;
    let writer = OlmMachine::new(sender, device_id!("WRITER")).await;
    writer
        .share_room_key(&room, std::iter::empty(), EncryptionSettings::default())
        .await?;
    let encrypted = writer
        .encrypt_room_event(&room, RoomMessageEventContent::text_plain(BODY))
        .await?;
    let export = writer.store().export_room_keys(|_| true).await?;
    let keys = temp.join("fixture.keys");
    fs::write(&keys, encrypt_room_key_export(&export, PASSPHRASE, 1)?)?;
    let result = client
        .encryption()
        .import_room_keys(keys.clone(), PASSPHRASE)
        .await?;
    assert_eq!(result.imported_count, 1);
    fs::remove_file(keys)?;
    Ok(
        json!({"type":"m.room.encrypted","sender":sender,"origin_server_ts":60,
        "event_id":"$history","content":encrypted.content}),
    )
}

async fn read_history(client: &Client, event: &Value) -> Test {
    let room = client
        .get_room(&RoomId::parse(ROOM)?)
        .ok_or("saved room missing")?;
    let decrypted = room
        .decrypt_event(&serde_json::from_value(event.clone())?, None)
        .await?;
    let plain: Value = serde_json::from_str(decrypted.raw().json().get())?;
    assert_eq!(plain["content"]["body"], BODY);
    Ok(())
}

async fn exercise(root: &Path, url: &str) -> Test {
    let base = crate::auth::base()?;
    assert_eq!(base, root.join("data/cerebrorustpreview"));
    assert_eq!(crate::auth::SCOPE, "1ee8712d-9619-4213-952f-afcff701fe8b");
    let private = crate::app_home()?.join("private-room");
    assert_eq!(private, root.join("config/cerebro/herdr/private-room"));
    let dir = base.join("sessions").join(SLOT);
    let history = root.join("encrypted.json");
    if env::var("CEREBRO_UPGRADE_PHASE").as_deref() == Ok("write") {
        crate::ensure(&dir)?;
        crate::save(
            &base.join("accounts.json"),
            &json!({"version":1,"active":null,
        "accounts":[{"store_id":SLOT,"user_id":OWNER,"homeserver":"https://example.org"},
        {"store_id":"30000000-0000-4000-8000-000000000002","user_id":"@second:example.org",
        "homeserver":"https://example.org"}]}),
        )?;
        crate::save(&private.join("active.json"), &SLOT)?;
        let client = reader(url, &dir).await?;
        client.sync_once(Default::default()).await?;
        let encrypted = seed(&client, root).await?;
        read_history(&client, &encrypted).await?;
        crate::save(&history, &encrypted)?;
        return Ok(());
    }
    // No fresh login, sync or key import after installing the next build.
    assert_eq!(env::var("CEREBRO_UPGRADE_PHASE")?, "read");
    let encrypted = crate::read_json(&history)?;
    let accounts = crate::auth::accounts()?;
    assert_eq!(accounts["active"], SLOT);
    assert_eq!(accounts["accounts"].as_array().map(Vec::len), Some(2));
    let links = crate::history::room_links(&private)?;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].binding.room, ROOM);
    assert_eq!(links[0].binding.slot.to_string(), SLOT);
    assert!(links[0].binding.encrypted);
    let (activity, resumed) = super::Activity::restore(private.join(format!("unread-{SLOT}.json")));
    assert!(resumed);
    assert_eq!(activity.total(), 3);
    assert_eq!(activity.latest.get(ROOM), Some(&53));
    let client = reader(url, &dir).await?;
    read_history(&client, &encrypted).await
}

#[tokio::test]
#[ignore = "run by app/checks/upgrade.sh with two real installers"]
async fn upgrade_keeps_encrypted_history() -> Test {
    let root =
        PathBuf::from(env::var_os("CEREBRO_UPGRADE_ROOT").ok_or("use app/checks/upgrade.sh")?);
    assert!(root.is_absolute() && root.join(".disposable").is_file());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::time::timeout(std::time::Duration::from_secs(90), async {
        tokio::select! {
            result=exercise(&root,&url)=>result,
            result=serve(listener)=>result.and(Err("loopback server stopped".into())),
        }
    })
    .await?
}
