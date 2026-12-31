// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use directories::ProjectDirs;
use matrix_sdk::{
    Client,
    config::SyncSettings,
    ruma::{
        api::client::room::create_room,
        events::{
            InitialStateEvent,
            room::{encryption::RoomEncryptionEventContent, message::RoomMessageEventContent},
        },
        serde::Raw,
    },
};
use serde_json::json;
use std::{env, fs, path::Path, time::Duration};
use uuid::Uuid;

const URL: &str = "https://127.0.0.1:47965";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

async fn sync(client: &Client) -> Result<()> {
    client
        .sync_once(SyncSettings::default().timeout(Duration::from_millis(250)))
        .await?;
    Ok(())
}

#[tokio::main(worker_threads = 3)]
async fn main() -> Result<()> {
    let root = fs::canonicalize(env::var("CEREBRO_FIXTURES")?)?;
    let base = root.join("verify");
    let ui = if env::current_dir()? == root.join("recency") {
        root.join("recency")
    } else {
        root.join("compose")
    };
    let lab = if env::current_dir()? == ui {
        &ui
    } else {
        &base
    };
    assert_eq!(&env::current_dir()?, lab);
    assert_eq!(Path::new(&env::var("HOME")?), lab.join("home"));
    assert_eq!(
        env::var("DBUS_SESSION_BUS_ADDRESS")?,
        if lab == &ui {
            format!("unix:path={}/runtime/testbus", ui.display())
        } else {
            fs::read_to_string("bus")?
        }
    );
    let project = ProjectDirs::from("ai", "cornball", "Cerebro Rust Preview").ok_or("path")?;
    let dir = project.data_local_dir();
    assert!(dir.starts_with(lab));
    let slot = Uuid::new_v4();
    let phrase = Uuid::new_v4().to_string();
    let db = dir.join("sessions").join(slot.to_string());
    fs::create_dir_all(&db)?;
    let pass = fs::read_to_string(base.join("pass"))?;
    let owner = Client::builder()
        .homeserver_url(URL)
        .sqlite_store(&db, Some(&phrase))
        .build()
        .await?;
    let peer = Client::builder().homeserver_url(URL).build().await?;
    owner
        .matrix_auth()
        .login_username("owner", pass.trim())
        .send()
        .await?;
    peer.matrix_auth()
        .login_username("alex", pass.trim())
        .send()
        .await?;
    sync(&owner).await?;
    sync(&peer).await?;
    let enc = InitialStateEvent::new(
        Default::default(),
        RoomEncryptionEventContent::with_recommended_defaults(),
    );
    let mut req = create_room::v3::Request::new();
    req.invite = vec![peer.user_id().ok_or("no peer")?.to_owned()];
    req.is_direct = true;
    req.name = Some("Alex".to_string());
    req.initial_state = vec![Raw::new(&enc)?.cast()];
    let room = owner.create_room(req).await?;
    let mut notes = create_room::v3::Request::new();
    notes.name = Some("Note to Self".to_string());
    notes.initial_state = vec![Raw::new(&enc)?.cast()];
    let notes = owner.create_room(notes).await?;
    let mut group = create_room::v3::Request::new();
    group.name = Some("Reading group".to_string());
    owner.create_room(group).await?;
    let other = peer.join_room_by_id(room.room_id()).await?;
    sync(&owner).await?;
    sync(&peer).await?;
    assert!(room.encryption_state().is_encrypted());
    assert!(other.encryption_state().is_encrypted());
    assert!(notes.encryption_state().is_encrypted());
    fs::write("synthetic-room", room.room_id().as_str())?;
    fs::write("synthetic-notes", notes.room_id().as_str())?;
    for (out, text) in [
        (false, "Are you still up for the train on Saturday?"),
        (true, "Yes! I can meet you at the station at 9."),
        (false, "Perfect. I’ll bring coffee."),
        (true, "I’ll grab the tickets. See you there!"),
    ] {
        let sender = if out { &room } else { &other };
        sender
            .send(RoomMessageEventContent::text_plain(text))
            .await?;
        sync(&owner).await?;
        sync(&peer).await?;
    }
    let account = json!({"version":1,"active":slot,"accounts":[{
        "store_id":slot,"user_id":owner.user_id(),"homeserver":URL
    }]});
    let saved = json!({"store_id":slot,"homeserver":URL,"passphrase":phrase,
        "session":owner.matrix_auth().session()});
    let entry = keyring::Entry::new(
        "twayblade.herdr.1ee8712d-9619-4213-952f-afcff701fe8b",
        &format!("session-{slot}"),
    )?;
    entry.set_password(&saved.to_string())?;
    fs::write(dir.join("accounts.json"), serde_json::to_vec(&account)?)?;
    fs::File::create(dir.join("instance.lock"))?;
    println!("Synthetic encrypted room and four events stored.");
    Ok(())
}
