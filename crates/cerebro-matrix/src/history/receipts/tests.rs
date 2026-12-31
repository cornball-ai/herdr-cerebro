// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{super::Activity, Outgoing, View, WINDOW, private_marker};
use matrix_sdk::{deserialized_responses::TimelineEvent, ruma::RoomId, sync::SyncResponse};
use serde_json::{Value, json};

mod wire;

type Test = Result<(), Box<dyn std::error::Error>>;
const OWNER: &str = "@me:example.org";
const ROOM: &str = "!group:example.org";

fn message(id: &str) -> Value {
    json!({"type":"m.room.message", "event_id":id, "sender":"@member:example.org",
        "origin_server_ts":42, "content":{"msgtype":"m.text","body":"private message"}})
}

fn sync(
    events: &[Value],
    receipts: Value,
    marker: Option<&str>,
) -> Result<SyncResponse, Box<dyn std::error::Error>> {
    let mut response = SyncResponse::default();
    let update = response
        .rooms
        .joined
        .entry(RoomId::parse(ROOM)?)
        .or_default();
    for event in events {
        update
            .timeline
            .events
            .push(TimelineEvent::from_plaintext(serde_json::from_value(
                event.clone(),
            )?));
    }
    update.ephemeral.push(serde_json::from_value(
        json!({"type":"m.receipt","content":receipts}),
    )?);
    if let Some(event) = marker {
        update.account_data.push(serde_json::from_value(json!({
            "type":"m.fully_read","content":{"event_id":event}
        }))?);
    }
    Ok(response)
}

#[test]
fn other_device_clears_through_its_event_only_even_in_the_same_sync() -> Test {
    for kind in ["m.read", "m.read.private", "m.fully_read"] {
        let mut feed = Activity::default();
        let (receipts, marker) = if kind == "m.fully_read" {
            (json!({}), Some("$a"))
        } else {
            (json!({"$a":{(kind):{(OWNER):{"ts":99999}}}}), None)
        };
        feed.sync(
            OWNER,
            sync(&[message("$a"), message("$b")], receipts, marker)?,
        );
        assert_eq!(feed.total(), 1, "{kind}");
        let checkpoint = serde_json::to_string(&feed.unread)?;
        assert!(!checkpoint.contains("private message"));
        feed.unread = serde_json::from_str(&checkpoint)?;
        let unrelated = json!({
            "$b":{"m.read":{"@other:example.org":{}}},
            "$a":{"m.read.private":{(OWNER):{"ts":999999}}},
            "$unknown":{"m.read":{(OWNER):{}}}
        });
        feed.sync(OWNER, sync(&[], unrelated, None)?);
        assert_eq!(feed.total(), 1);
        assert!(feed.sync(
            OWNER,
            sync(&[], json!({"$b":{"m.read.private":{(OWNER):{}}}}), None)?
        ));
        assert_eq!(feed.total(), 0);
        assert!(!feed.unread.contains_key(ROOM));
        assert_eq!(feed.revisions[ROOM], 1);
    }
    Ok(())
}

#[test]
fn thread_and_main_receipts_preserve_other_conversations() -> Test {
    let mut feed = Activity::default();
    let mut reply = message("$reply");
    reply["content"]["m.relates_to"] = json!({"rel_type":"m.thread","event_id":"$topic"});
    let events = [message("$before"), reply, message("$after")];
    let read = json!({"$after":{"m.read":{(OWNER):{"thread_id":"main"}}}});
    feed.sync(OWNER, sync(&events, read, None)?);
    assert_eq!(feed.total(), 1);
    for thread in ["main", "$unrelated"] {
        let receipt = json!({"$reply":{"m.read.private":{(OWNER):{"thread_id":thread}}}});
        feed.sync(OWNER, sync(&[], receipt, None)?);
        assert_eq!(feed.total(), 1);
    }
    let receipt = json!({"$reply":{"m.read.private":{(OWNER):{"thread_id":"$topic"}}}});
    feed.sync(OWNER, sync(&[], receipt, None)?);
    assert_eq!(feed.total(), 0);
    Ok(())
}

#[test]
fn receipts_on_reactions_and_own_replies_clear_only_earlier_messages() -> Test {
    let mut feed = Activity::default();
    let mut own = message("$mine");
    own["sender"] = json!(OWNER);
    let reaction =
        json!({"type":"m.reaction","event_id":"$reaction","sender":"@member:example.org"});
    let events = [message("$a"), reaction, message("$b"), own, message("$c")];
    feed.sync(OWNER, sync(&events, json!({}), None)?);
    feed.sync(OWNER, sync(&events, json!({}), None)?);
    assert_eq!(feed.total(), 3);
    feed.sync(OWNER, sync(&[], json!({}), Some("$reaction"))?);
    assert_eq!(feed.total(), 2);
    feed.sync(OWNER, sync(&[], json!({}), Some("$mine"))?);
    assert_eq!(feed.total(), 1);
    Ok(())
}

#[test]
fn a_room_marker_covers_the_older_prefix_without_unbounded_storage() -> Test {
    let mut feed = Activity {
        unread: serde_json::from_value(json!({(ROOM):{"count":17,"latest":1}}))?,
        ..Activity::default()
    };
    assert!(!feed.read_through(ROOM, "$unknown", None));
    assert_eq!(feed.total(), 17);
    for n in 0..=WINDOW {
        feed.incoming(ROOM, OWNER, &message(&format!("${n}")));
    }
    assert_eq!(feed.unread[ROOM].positions.len(), WINDOW);
    assert!(!feed.read_through(ROOM, "$0", None));
    assert_eq!(feed.total(), 18 + WINDOW as u64);
    assert!(feed.read_through(ROOM, "$1", None));
    assert_eq!(feed.total(), WINDOW as u64 - 1);
    Ok(())
}

#[test]
fn only_the_rendered_tail_can_be_acknowledged_and_never_publicly() -> Test {
    let result = json!({"items":[{"event":"$first"},{"event":"$last"}]});
    let view = View::new("current".into(), &result);
    assert!(view.matches("current", &view.token));
    assert!(!view.matches("other", &view.token));
    assert!(!view.matches("current", "$forged"));
    assert!(!View::new("current".into(), &result).matches("current", &view.token));
    let event = view.event.ok_or("missing target")?;
    assert_eq!(event.as_str(), "$last");
    let receipts = private_marker(event.clone());
    assert_eq!(receipts.fully_read.as_ref(), Some(&event));
    assert_eq!(receipts.private_read_receipt.as_ref(), Some(&event));
    assert!(receipts.public_read_receipt.is_none());
    Ok(())
}

#[test]
fn a_visible_placeholder_clears_locally_without_a_remote_receipt() -> Test {
    for items in [json!([]), json!([{"event":"$locked","locked":true}])] {
        let view = View::new("current".into(), &json!({"items":items}));
        let mut feed = Activity::default();
        feed.incoming(ROOM, OWNER, &message("$locked"));
        assert!(feed.seen(ROOM, "stale", &view)?.is_none());
        assert_eq!(feed.total(), 1);
        assert!(feed.seen(ROOM, &view.token, &view)?.is_none());
        assert_eq!(feed.total(), 0);
    }
    Ok(())
}

#[test]
fn repeated_polls_coalesce_and_failed_sends_can_retry() -> Test {
    use matrix_sdk::ruma::EventId;
    use std::time::{Duration, Instant};
    let mut out = Outgoing::default();
    let a = EventId::parse("$a")?;
    let b = EventId::parse("$b")?;
    let c = EventId::parse("$c")?;
    let now = Instant::now();
    assert!(out.enqueue(&a, now));
    assert!(!out.enqueue(&a, now));
    assert!(!out.enqueue(&b, now));
    assert!(!out.enqueue(&c, now));
    assert_eq!(out.finish(a, true), Some(c.clone()));
    assert_eq!(out.finish(c.clone(), false), None);
    assert!(!out.enqueue(&c, Instant::now()));
    let later = Instant::now() + Duration::from_secs(31);
    assert!(out.enqueue(&c, later));
    assert_eq!(out.finish(c.clone(), true), None);
    assert!(!out.enqueue(&c, later));
    Ok(())
}
