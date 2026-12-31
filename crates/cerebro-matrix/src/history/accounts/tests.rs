// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::{Activity, Binding};
use super::*;
use crate::{app_home, auth::Desktop, save, verification::Incoming};
use matrix_sdk::{Client, reqwest::Certificate};
use std::path::Path;

#[cfg(not(feature = "calls"))]
#[tokio::test]
async fn chat_only_has_no_calls_and_rejects_controls() {
    let bars = Bars::default();
    let status = bars.request(&json!({"args":["call-bar"]})).await;
    assert_eq!(status, Ok(json!({"call":null})));
    for action in ["call", "call-control", "call-preview"] {
        assert_eq!(bars.request(&json!({"args":[action]})).await, Err(STALE));
    }
}

#[tokio::test]
async fn retry_only_the_selected_failed_account_without_replaying_a_choice() {
    let mut accounts = Accounts::default();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    accounts.failed.insert(a, ("first", Instant::now()));
    accounts.failed.insert(b, ("second", Instant::now()));
    assert_eq!(
        accounts.verification(&json!({"slot":b})).await,
        Err("second")
    );
    for body in [
        json!({"retry":true}),
        json!({"slot":b,"retry":true,"choice":"start"}),
        json!({"slot":b,"retry":true,"token":Uuid::new_v4()}),
    ] {
        assert_eq!(accounts.verification(&body).await, Err(STALE));
    }
    assert_eq!(accounts.failed.len(), 2);
    assert_eq!(
        accounts.verification(&json!({"slot":b,"retry":true})).await,
        Err(STARTING)
    );
    assert!(!accounts.failed.contains_key(&b));
    assert_eq!(
        accounts.verification(&json!({"slot":a})).await,
        Err("first")
    );
}

#[test]
fn same_room_two_logins_keeps_two_tickets_and_sender_names() {
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let list = |slot: Uuid, owner: &str, unread: u64| {
        json!({"slot":slot,"account":owner,
        "choices":[{"key":slot,"room":"!same:example.org","search":[],"unread":unread}],
        "invitations":[{"key":slot,"room":"!other:example.org","search":[]} ]})
    };
    let both = combine(
        vec![list(a, "@a:example.org", 0), list(b, "@b:example.org", 1)],
        Some(a),
        0,
        0,
    );
    assert_eq!(both["slot"], json!(a));
    assert_eq!(both["choices"][0]["key"], json!(b));
    assert_eq!(both["choices"][1]["account"], "@a:example.org");
    assert_eq!(both["invitations"][1]["account"], "@b:example.org");
    let offline = combine(vec![list(b, "@b:example.org", 1)], Some(a), 0, 1);
    assert!(offline["slot"].is_null());
    assert_eq!(offline["unavailable"], 1);
}

#[test]
fn combine_invites_without_overwriting_room_activity() {
    let mut total = json!({"activity":{}});
    for name in ["one", "two"] {
        merge_badge(
            &mut total,
            json!({name:[1,0,{}],"unread-invites":[0,0,{"unread":2}]}),
            3,
        );
    }
    assert_eq!(total["unread"], 6);
    assert_eq!(total["activity"]["unread-invites"][2]["unread"], 4);
    assert!(total["activity"]["one"].is_array() && total["activity"]["two"].is_array());
}

#[test]
fn active_verification_takes_precedence_on_either_account() {
    let (a, b, id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let mut badge = json!({});
    verification_target(&mut badge, a, None, None);
    verification_target(&mut badge, b, None, Some(true));
    assert!(badge["verifySlot"].is_null());
    verification_target(&mut badge, a, None, Some(false));
    assert_eq!(badge["verifySlot"], json!(a));
    assert!(badge["verification"].is_null());
    verification_target(&mut badge, a, Some((Uuid::new_v4(), false)), Some(false));
    assert_eq!(badge["incoming"], false);
    verification_target(&mut badge, b, Some((id, true)), Some(true));
    verification_target(&mut badge, a, None, Some(false));
    verification_target(&mut badge, a, Some((Uuid::new_v4(), false)), Some(false));
    assert_eq!(
        badge,
        json!({"verifySlot":b,"verification":id,"incoming":true})
    );
}

#[test]
fn late_key_invalidates_history_and_topics_without_changing_unread() {
    let mut activity = Activity::default();
    activity.revisions.insert("other".into(), 7);
    activity.keys_arrived(Some(vec!["room".into()]));
    assert_eq!(activity.revisions.get("room"), Some(&1));
    assert_eq!(activity.topic_epochs.get("room"), Some(&1));
    assert_eq!(activity.revisions.get("other"), Some(&7));
    activity.keys_arrived(None);
    assert_eq!(activity.revisions.get("other"), Some(&8));
    assert_eq!(activity.topic_epochs.get("room"), Some(&2));
    assert_eq!(activity.total(), 0);
}

type Test<T> = std::result::Result<T, Box<dyn std::error::Error>>;

async fn login(root: &Path, fixture: &Value, name: &str) -> Test<Desktop> {
    let url = "https://127.0.0.1:18448";
    assert_eq!(fixture["homeserver"], url);
    let ca = Certificate::from_pem(&std::fs::read(root.join("ca.crt"))?)?;
    let client = Client::builder()
        .homeserver_url(url)
        .add_root_certificates(vec![ca])
        .build()
        .await?;
    client
        .matrix_auth()
        .login_username(name, fixture[name].as_str().ok_or("missing fixture user")?)
        .await?;
    client.sync_once(Default::default()).await?;
    Ok(Desktop {
        verification: Incoming::new(&client),
        client,
        slot: Uuid::new_v4(),
    })
}

#[tokio::test]
#[ignore = "requires two disposable local Synapse accounts and an empty test profile"]
async fn two_senders_in_one_encrypted_room() -> Test<()> {
    let root = std::path::PathBuf::from(std::env::var("CEREBRO_TEST_SYNAPSE")?);
    let profile = app_home()?.join("private-room");
    assert!(profile.starts_with(&root) && !profile.exists());
    std::fs::create_dir_all(&profile)?;
    let fixture = serde_json::from_slice(&std::fs::read(root.join("fixture.json"))?)?;
    let alice = login(&root, &fixture, "alice").await?;
    let bob = login(&root, &fixture, "bob").await?;
    let a = alice.slot;
    let b = bob.slot;
    let room = crate::create::direct(&alice, bob.client.user_id().ok_or("user")?).await?;
    bob.client.join_room_by_id(room.room_id()).await?;
    let rid = room.room_id().to_string();
    let mut accounts = Accounts::default();
    for (name, d) in [("alice", alice), ("bob", bob)] {
        let initial = d.client.sync_once(Default::default()).await?;
        let owner = d.client.user_id().ok_or("user")?.to_string();
        let binding = Binding {
            slot: d.slot,
            room: rid.clone(),
            owner,
            peer: String::new(),
            key: d.slot,
            label: "Shared".into(),
            encrypted: true,
            allow_plain: false,
            draft_key: None,
        };
        save(&profile.join(format!("{}.binding", d.slot)), &binding)?;
        save(
            &profile.join(format!("{}.space", d.slot)),
            &json!({"space":name,"tab":"chat"}),
        )?;
        let live = Live::start(d, initial)?;
        live.track_keys().await;
        accounts.insert(live)?;
    }
    accounts.default = Some(a);
    let mut deferred = None;
    save(
        &profile.join("space.json"),
        &json!({"space":"main","tab":"chat"}),
    )?;
    let slow = Uuid::new_v4();
    accounts
        .starting
        .insert(slow, tokio::spawn(std::future::pending()));
    let partial = accounts
        .request(&json!({"args":["state","main","chat",""]}), &mut deferred)
        .await?;
    assert_eq!(partial["connected"], 2);
    assert_eq!(partial["connecting"], 1);
    assert_eq!(
        accounts.verification(&json!({"slot":slow})).await,
        Err(STARTING)
    );
    assert!(
        accounts
            .request(
                &json!({"args":["state","unbound","chat",""]}),
                &mut deferred
            )
            .await
            .is_err()
    );
    accounts
        .starting
        .remove(&slow)
        .ok_or("pending task")?
        .abort();
    accounts
        .failed
        .insert(slow, ("Session rejected", Instant::now()));
    assert_eq!(
        accounts.verification(&json!({"slot":slow})).await,
        Err("Session rejected")
    );
    accounts.failed.remove(&slow);
    let list = accounts
        .request(
            &json!({"args":["list","picker","overlay",""]}),
            &mut deferred,
        )
        .await?;
    let choices: Vec<_> = list["choices"]
        .as_array()
        .ok_or("list")?
        .iter()
        .filter(|row| row["room"] == rid)
        .collect();
    assert_eq!(choices.len(), 2);
    for choice in choices {
        let owner = accounts
            .route(
                "open",
                "picker",
                "overlay",
                choice["key"].as_str().ok_or("ticket")?,
            )
            .await?;
        assert_eq!(choice["slot"], json!(owner));
    }
    let badge = accounts.badge()?;
    for (name, slot, other) in [("alice", a, b), ("bob", b, a)] {
        accounts.default = Some(other);
        let sender = accounts.ready[&slot]
            .desktop
            .client
            .user_id()
            .ok_or("user")?
            .to_string();
        assert!(badge["activity"][name].is_array());
        let status = accounts.verification(&json!({"slot":slot})).await?;
        assert_eq!(status["slot"], json!(slot));
        assert_eq!(status["user"], sender);
        assert!(accounts.verification(&json!({"slot":slow})).await.is_err());
        let mut settings = json!({"accounts":[{"id":slot}]});
        accounts.settings(&mut settings, "list");
        assert_eq!(settings["accounts"][0]["trusted"], status["trusted"]);
        assert_eq!(settings["accounts"][0]["verifying"], false);
        let state = accounts
            .request(&json!({"args":["state",name,"chat",""]}), &mut deferred)
            .await?;
        assert_eq!(state["account"], sender);
        assert_eq!(state["slot"], json!(slot));
        let message = |key: Uuid| {
            json!({"args":["send",name,"chat",""],"body":{
            "transaction":Uuid::new_v4(),"key":key,"text":"Synthetic account routing test"}})
        };
        assert!(
            accounts
                .request(&message(other), &mut deferred)
                .await
                .is_err()
        );
        let result = accounts.request(&message(slot), &mut deferred).await?;
        assert_eq!(result["encrypted"], true);
        let event = matrix_sdk::ruma::EventId::parse(result["event"].as_str().ok_or("event")?)?;
        let raw = room.event(&event, None).await?;
        let event: Value = serde_json::from_str(raw.raw().json().get())?;
        assert_eq!(event["sender"], sender);
        if slot == a {
            let root = result["event"].clone();
            let mut latest = root.clone();
            for quote in [false, false, true] {
                let mut request = message(slot);
                request["body"]["thread"] = root.clone();
                if quote {
                    request["body"]["reply"] = latest.clone();
                }
                let response = accounts.request(&request, &mut deferred).await?;
                assert_eq!(response["encrypted"], true);
                let id =
                    matrix_sdk::ruma::EventId::parse(response["event"].as_str().ok_or("reply")?)?;
                let raw = room.event(&id, None).await?;
                let reply: Value = serde_json::from_str(raw.raw().json().get())?;
                let relation = &reply["content"]["m.relates_to"];
                assert_eq!(relation["rel_type"], "m.thread");
                assert_eq!(relation["event_id"], root);
                assert_eq!(relation["m.in_reply_to"]["event_id"], latest);
                assert_eq!(relation["is_falling_back"] == true, !quote);
                latest = response["event"].clone();
            }
            let fixture = profile.join("sample.txt");
            std::fs::write(&fixture, b"test")?;
            let ticket = crate::draft::ticket()?;
            let token = ticket["id"].as_str().ok_or("ticket")?;
            let dir = std::path::Path::new(ticket["dir"].as_str().ok_or("draft dir")?);
            crate::save(
                &dir.join(format!("{token}.draft")),
                &json!({"path":fixture}),
            )?;
            let mut attachment = message(slot);
            attachment["body"]["thread"] = root.clone();
            attachment["body"]["file"] = crate::files::pick(Some(token))?;
            accounts.request(&attachment, &mut deferred).await?;
            let sent = deferred.take().ok_or("missing upload")?.await?;
            let id = matrix_sdk::ruma::EventId::parse(sent["event"].as_str().ok_or("file")?)?;
            let raw = room.event(&id, None).await?;
            let file: Value = serde_json::from_str(raw.raw().json().get())?;
            assert!(file["content"]["file"]["url"].is_string());
            let relation = &file["content"]["m.relates_to"];
            assert_eq!(relation["rel_type"], "m.thread");
            assert_eq!(relation["event_id"], root);
            assert_eq!(relation["m.in_reply_to"]["event_id"], latest);
            assert_eq!(relation["is_falling_back"], true);
        }
    }
    accounts.ready.remove(&a);
    assert!(accounts.route("send", "alice", "chat", "").await.is_err());
    Ok(())
}
