// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Exercise the SDK against a loopback homeserver with a synthetic session.

use super::{Activity, OWNER, ROOM, Test, message};
use crate::history::dates::restore_bound_rooms;
use matrix_sdk::{
    Client,
    authentication::matrix::MatrixSession,
    reqwest,
    ruma::{EventId, RoomId, api::MatrixVersion},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

const QUIET: &str = "!read-bridge:example.org";

#[path = "upgrade.rs"]
mod upgrade;

async fn serve(listener: TcpListener) -> Test {
    let mut synced = false;
    let mut recovery_pages = 0;
    loop {
        let (socket, _) = listener.accept().await?;
        let mut stream = BufReader::new(socket);
        let mut request = String::new();
        while !request.ends_with("\r\n\r\n") {
            if stream.read_line(&mut request).await? == 0 {
                return Err("incomplete request".into());
            }
        }
        let size = request
            .lines()
            .filter_map(|s| s.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(Ok(0), |(_, s)| s.trim().parse::<usize>())?;
        assert!(size < 1024 * 1024);
        let mut body = vec![0; size];
        stream.read_exact(&mut body).await?;
        let path = request.split_whitespace().nth(1).ok_or("no path")?;
        assert!(!path.contains("/receipt/"), "unexpected receipt: {path}");
        let marker = path.ends_with("/read_markers");
        let reply = if path.contains("/sync?") && synced {
            assert_eq!(recovery_pages, 2);
            json!({"next_batch":"three","rooms":{
              "leave":{(QUIET):{"timeline":{"events":[]}}},
              "join":{(ROOM):{"ephemeral":{"events":[{"type":"m.receipt","content":{
                "$tail":{"m.read":{"@ada:example.org":{"ts":125}}}
              }}]}}}
            }})
        } else if path.contains("/sync?") {
            synced = true;
            json!({"next_batch":"two","rooms":{"join":{(ROOM):{
                "timeline":{"events":[message("$old"),message("$tail")]},
                "state":{"events":[{"type":"m.room.member","state_key":"@ada:example.org",
                    "sender":"@ada:example.org","event_id":"$profile","origin_server_ts":1,
                    "content":{"membership":"join","displayname":"Ada",
                      "avatar_url":"mxc://example.org/ada"}}]},
                "ephemeral":{"events":[{"type":"m.receipt","content":{
                    "$old":{"m.read.private":{(OWNER):{"ts":123},"@quiet:example.org":{"ts":112}},
                        "m.read":{"@ada:example.org":{"ts":121},"@member:example.org":{"ts":111}}},
                    "$edit":{"m.read":{"@ada:example.org":{"ts":122,"thread_id":"main"},
                        "@lee:example.org":{"ts":122,"thread_id":"main"}}},
                    "$child":{"m.read":{"@lee:example.org":{"ts":124,"thread_id":"$old"}}}
                }}]}
            }, (QUIET):{"timeline":{"events":[]}}}}})
        } else if path.contains("/messages?") {
            let quiet = path.contains("read-bridge");
            assert!(path.contains(if quiet { "limit=32" } else { "limit=1" }));
            let mut event = message("$tail");
            event["room_id"] = json!(if quiet { QUIET } else { ROOM });
            if quiet {
                assert!(request.starts_with("GET ") && path.contains("filter="));
                recovery_pages += 1;
                assert!(
                    recovery_pages <= 2,
                    "re-read an already recovered or left room"
                );
                if recovery_pages == 1 {
                    event["content"]["m.relates_to"] = json!({"rel_type":"m.replace"});
                    json!({"start":"newest","end":"older","chunk":[event]})
                } else {
                    assert!(path.contains("from=older"));
                    event["origin_server_ts"] = json!(27);
                    json!({"start":"older","chunk":[event]})
                }
            } else {
                json!({"start":"newest","chunk":[event]})
            }
        } else if path.contains("/keys/upload") {
            json!({"one_time_key_counts":{"signed_curve25519":50}})
        } else {
            json!({})
        }
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
            Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        stream.write_all(response.as_bytes()).await?;
        if marker {
            assert!(request.starts_with("POST /_matrix/client/v3/rooms/"));
            assert!(path.contains("group"));
            assert_eq!(
                serde_json::from_slice::<Value>(&body)?,
                json!({"m.fully_read":"$tail","m.read.private":"$tail"})
            );
            return Ok(());
        }
    }
}

// The enclosing SDK fixture bounds the wait for the background lookup.
async fn read_positions(
    readers: &mut crate::history::readers::Readers,
    room: &matrix_sdk::Room,
    peer: &str,
    epoch: u64,
    event: &str,
) -> (Value, crate::avatars::Senders) {
    loop {
        let mut photos = Vec::new();
        let seen = readers.snapshot(room, peer, epoch, &mut photos).await;
        if !seen[event].is_null() {
            return (seen, photos);
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn sdk_sync_consumes_a_private_receipt_and_posts_only_private_markers() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let reader = async {
        let client = Client::builder()
            .http_client(reqwest::Client::builder().no_proxy().build()?)
            .homeserver_url(url)
            .server_versions([MatrixVersion::V1_11])
            .build()
            .await?;
        let session: MatrixSession = serde_json::from_value(json!({
            "user_id":OWNER,"device_id":"READER","access_token":"fixture"
        }))?;
        client.restore_session(session).await?;
        let sync = client.sync_once(Default::default()).await?;
        let room = client
            .get_room(&RoomId::parse(ROOM)?)
            .ok_or("missing room")?;
        // Restore photos from the SDK before Activity sees any receipts.
        // A hidden edit belongs to the preceding visible row.
        let events = [
            message("$old"),
            json!({"event_id":"$edit","content":{
                "m.relates_to":{"rel_type":"m.replace","event_id":"$old"}}}),
            json!({"event_id":"$child","content":{
                "m.relates_to":{"rel_type":"m.thread","event_id":"$old"}}}),
            message("$tail"),
        ];
        let rows = [
            json!({"event":"$old","sender":"@member:example.org"}),
            json!({"event":"$child","sender":OWNER,"thread":"$old"}),
            json!({"event":"$tail","sender":OWNER}),
        ];
        let binding = uuid::Uuid::new_v4();
        let mut readers = crate::history::readers::Readers::new(binding, events.iter(), &rows);
        let (seen, photos) = read_positions(&mut readers, &room, "", 0, "$old").await;
        assert_eq!(seen["$old"]["count"], 2);
        assert_eq!(seen["$old"]["people"][0]["name"], "Ada");
        assert_eq!(seen["$child"]["count"], 1);
        assert_eq!(seen["$child"]["people"][0]["id"], "@lee:example.org");
        assert_eq!(photos.len(), 1);
        assert_eq!(photos[0].1.as_str(), "mxc://example.org/ada");
        assert!(seen["$tail"].is_null());
        let mut refreshed = crate::history::readers::Readers::new(binding, events.iter(), &rows);
        refreshed.inherit(&mut readers);
        let mut retained = Vec::new();
        assert_eq!(refreshed.snapshot(&room, "", 0, &mut retained).await, seen);
        assert_eq!(retained, photos);
        readers = refreshed;
        let mut dm =
            crate::history::readers::Readers::new(uuid::Uuid::new_v4(), events.iter(), &rows);
        dm.inherit(&mut readers);
        assert!(
            dm.snapshot(&room, "@ada:example.org", 0, &mut Vec::new())
                .await
                .is_null()
        );
        let (seen, _) = read_positions(&mut dm, &room, "@ada:example.org", 0, "$old").await;
        assert_eq!(seen["$old"]["count"], 1);
        assert!(seen["$child"].is_null());
        // An upgraded, already-read Space has neither unread counts nor a
        // saved message date. Restore it without a room view or read marker.
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        crate::ensure(&dir)?;
        let path = dir.join("unread-fixture.json");
        crate::save(&path, &json!({}))?;
        let (legacy, resumed) = Activity::restore(path.clone());
        assert!(resumed && legacy.latest.is_empty());
        let quiet = client
            .get_room(&RoomId::parse(QUIET)?)
            .ok_or("missing quiet room")?;
        assert!(quiet.latest_event_timestamp().is_none());
        let before_open = Arc::new(Mutex::new(legacy));
        restore_bound_rooms(vec![quiet.clone()], before_open).await;
        let (restarted, resumed) = Activity::restore(path.clone());
        assert!(resumed);
        assert_eq!(restarted.latest.get(QUIET), Some(&27));
        assert_eq!(restarted.total(), 0);
        let current = Arc::new(Mutex::new(restarted));
        restore_bound_rooms(vec![quiet.clone()], current.clone()).await;
        let left = client.sync_once(Default::default()).await?;
        assert_ne!(quiet.state(), matrix_sdk::RoomState::Joined);
        {
            let mut f = current.lock().map_err(|_| "feed lock")?;
            f.sync(OWNER, left);
            assert_eq!(f.reader_epochs.get(ROOM), Some(&1));
            assert!(!f.revisions.contains_key(ROOM));
            f.save_dates();
        }
        let (seen, _) = read_positions(&mut readers, &room, "", 1, "$tail").await;
        assert_eq!(seen["$tail"]["people"][0]["name"], "Ada");
        assert_eq!(seen["$old"]["count"], 1);
        assert_eq!(seen["$old"]["people"][0]["id"], "@lee:example.org");
        assert!(!Activity::restore(path.clone()).0.latest.contains_key(QUIET));
        // A queued recovery must not fetch history or resurrect the left room.
        restore_bound_rooms(vec![quiet], current).await;
        assert!(!Activity::restore(path.clone()).0.latest.contains_key(QUIET));
        // Also cover a leave that happened before the worker resumed sync.
        crate::save(&path, &json!({(QUIET):{"count":1,"latest":27}}))?;
        crate::save(
            &path.with_extension("dates.json"),
            &json!({(ROOM):42, (QUIET):27}),
        )?;
        let (mut stale, _) = Activity::restore(path.clone());
        stale.retain_joined(&client);
        stale.persist()?;
        stale.save_dates();
        let (clean, _) = Activity::restore(path);
        assert_eq!(clean.total(), 0);
        assert_eq!(clean.latest.get(ROOM), Some(&42));
        assert!(!clean.latest.contains_key(QUIET));
        std::fs::remove_dir_all(dir)?;
        // Simulate a pre-upgrade badge. The old receipt isn't at the head.
        let old = Arc::new(Mutex::new(Activity {
            unread: serde_json::from_value(json!({(ROOM):{"count":2,"latest":42}}))?,
            ..Activity::default()
        }));
        super::super::restore_positions(client.clone(), old.clone()).await;
        {
            let mut old = old.lock().map_err(|_| "feed lock")?;
            assert_eq!(old.total(), 2);
            assert!(old.read_through(ROOM, "$tail", None));
            assert_eq!(old.total(), 0);
        }
        let feed = Arc::new(Mutex::new(Activity::default()));
        {
            let mut activity = feed.lock().map_err(|_| "feed lock")?;
            activity.sync(OWNER, sync);
            assert_eq!(activity.total(), 1);
            activity.queue_receipt(&feed, &room, &EventId::parse("$tail")?);
        }
        Test::Ok(())
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(serve(listener), reader)
    })
    .await??;
    Ok(())
}
