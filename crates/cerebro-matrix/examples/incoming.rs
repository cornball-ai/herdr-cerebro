// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use matrix_sdk::{
    Client,
    config::SyncSettings,
    ruma::{RoomId, events::room::message::RoomMessageEventContent},
};
use std::{env, fs, path::Path, time::Duration};
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = fs::canonicalize(env::var("CEREBRO_FIXTURES")?)?;
    let base = root.join("verify");
    let ui = root.join("recency");
    let lab = if env::current_dir()? == ui {
        &ui
    } else {
        &base
    };
    assert_eq!(&env::current_dir()?, lab);
    assert_eq!(Path::new(&env::var("HOME")?), lab.join("home"));
    let pass = fs::read_to_string(base.join("pass"))?;
    let client = Client::builder()
        .homeserver_url("https://127.0.0.1:47965")
        .build()
        .await?;
    let bridge = env::args().nth(1).as_deref() == Some("--bridge");
    let username = if bridge { "owner" } else { "alex" };
    client
        .matrix_auth()
        .login_username(username, pass.trim())
        .send()
        .await?;
    assert_eq!(
        client.user_id().ok_or("login")?.as_str(),
        format!("@{username}:cerebro3.invalid")
    );
    client
        .sync_once(SyncSettings::default().timeout(Duration::from_secs(1)))
        .await?;
    let id = RoomId::parse(fs::read_to_string("synthetic-room")?)?;
    let room = client.get_room(&id).ok_or("no fixture room")?;
    assert!(room.encryption_state().is_encrypted());
    if env::args().nth(1).as_deref() == Some("--media") {
        for (name, mime) in [
            ("picture.jpg", "image/jpeg"),
            ("music.mp3", "audio/mpeg"),
            ("movie.mp4", "video/mp4"),
        ] {
            let bytes = fs::read(ui.join(name))?;
            assert!(bytes.len() < 1024 * 1024);
            room.send_attachment(name, &mime.parse()?, bytes, Default::default())
                .await?;
        }
        room.send(RoomMessageEventContent::text_plain(
            "Meeting details https://example.invalid/meeting",
        ))
        .await?;
        println!("Posted synthetic attachments and one non-routable link in the test room.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--pages") {
        for n in 1..=81 {
            let event = room
                .send(RoomMessageEventContent::text_plain(format!("Schedule {n}")))
                .await?;
            assert!(event.encryption_info.is_some());
        }
        println!("Sent just over one page of encrypted fixture events.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--invite") {
        let mut req = matrix_sdk::ruma::api::client::room::create_room::v3::Request::new();
        req.name = Some("Friday book club".to_string());
        req.invite = vec![matrix_sdk::ruma::UserId::parse("@owner:cerebro3.invalid")?];
        client.create_room(req).await?;
        println!("Created a pending invitation on the isolated test server.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--bot") {
        use matrix_sdk::ruma::{
            api::client::room::create_room,
            events::{InitialStateEvent, room::encryption::RoomEncryptionEventContent},
            serde::Raw,
        };
        let owner = Client::builder()
            .homeserver_url("https://127.0.0.1:47965")
            .build()
            .await?;
        owner
            .matrix_auth()
            .login_username("owner", pass.trim())
            .send()
            .await?;
        let user = owner.user_id().ok_or("owner")?;
        assert_eq!(user.as_str(), "@owner:cerebro3.invalid");
        let bot_id = client.user_id().ok_or("bot")?;
        let enc = InitialStateEvent::new(
            Default::default(),
            RoomEncryptionEventContent::with_recommended_defaults(),
        );
        let mut req = create_room::v3::Request::new();
        req.name = Some("Schedule Bot".into());
        req.invite = vec![user.to_owned()];
        req.is_direct = true;
        req.initial_state = vec![Raw::new(&enc)?.cast()];
        let bot = client.create_room(req).await?;
        bot.send_state_event_raw(
            "io.element.functional_members",
            "",
            serde_json::json!({"service_members":[bot_id]}),
        )
        .await?;
        bot.send_state_event_raw(
            "m.bot.commands",
            bot_id.as_str(),
            serde_json::json!({"commands":[{"syntax":"plan"}]}),
        )
        .await?;
        owner.join_room_by_id(bot.room_id()).await?;
        for peer in [&owner, &client] {
            peer.sync_once(SyncSettings::default().timeout(Duration::from_secs(1)))
                .await?;
        }
        assert_eq!(
            bot.human_member_ids(matrix_sdk::RoomMemberships::ACTIVE)
                .await?
                .len(),
            1
        );
        let result = bot
            .send(RoomMessageEventContent::text_plain("Schedule ready."))
            .await?;
        assert!(result.encryption_info.is_some());
        println!("Disposable service bot sent an encrypted DM.");
        return Ok(());
    }
    if bridge {
        let icon = fs::read(lab.join("home/.config/cerebro/herdr/mods/win98/img/monitor.png"))?;
        assert!(icon.len() < 60000);
        let badge = client
            .media()
            .upload(&"image/png".parse()?, icon, None)
            .await?;
        room.send_state_event_raw(
            "m.bridge",
            "test://fixture",
            serde_json::json!({
                "bridgebot":client.user_id(), "channel":{"id":"test-room"},
                "protocol":{"id":"test","avatar_url":badge.content_uri}
            }),
        )
        .await?;
        println!("Added synthetic bridge metadata to the disposable room.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--typing") {
        room.typing_notice(true).await?;
        println!("Synthetic peer typing.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--avatar") {
        let icon = fs::read(lab.join("home/.config/cerebro/herdr/frame/welcome/herdr.png"))?;
        assert!(icon.len() < 32000);
        client
            .account()
            .upload_avatar(&"image/png".parse()?, icon)
            .await?;
        println!("Updated only the synthetic sender's avatar.");
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--tools") {
        for (id, title, status) in [
            ("a", "Check route", "succeeded"),
            ("b", "Read schedule", "succeeded"),
            ("c", "Find departure", "failed"),
        ] {
            let content = serde_json::json!({
                "msgtype":"m.notice","body":format!("{title} · {status}"),
                "org.agentteams.progress_only":true,
                "org.agentteams.run":{
                    "version":"1","run_id":"fixture",
                    "blocks":[{"type":"tool_call","tool_call_id":id,"tool_name":title,"status":status}]
                },
                "ai.cornball.agent":{
                    "v":1,"kind":"tool","tool_call_id":id,"title":title,"status":status
                }
            });
            let event = room.send_raw("m.room.message", content).await?;
            assert!(event.encryption_info.is_some());
        }
    }
    if env::args().nth(1).as_deref() == Some("--edits") {
        let initial = room
            .send(RoomMessageEventContent::text_plain("Meet at platform one."))
            .await?;
        assert!(initial.encryption_info.is_some());
        for text in [
            "Platform two.",
            "Meet at **platform three**.\nSee you there! 🚆",
        ] {
            let edit = serde_json::json!({"msgtype":"m.text","body":format!("* {text}"),
                "m.new_content":{"msgtype":"m.text","body":text},
                "m.relates_to":{"rel_type":"m.replace","event_id":initial.response.event_id}});
            let updated = room.send_raw("m.room.message", edit).await?;
            assert!(updated.encryption_info.is_some());
        }
        println!("Sent an encrypted message and two edits in the fixture.");
        return Ok(());
    }
    let message = if env::args().nth(1).as_deref() == Some("--markdown") {
        "## Meet at the station\nThe **blue line** is on time. 🚆\n\n- Bring a coat\n- Platform `3A`\n\nSee you at *nine*. 👋🏾"
    } else {
        "The train is on time."
    };
    let reply = room
        .send(RoomMessageEventContent::text_plain(message))
        .await?;
    assert!(reply.encryption_info.is_some());
    println!("Disposable peer sent an encrypted event.");
    Ok(())
}
