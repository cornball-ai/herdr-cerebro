// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Result, auth::Desktop, history::safe_label};
use matrix_sdk::ruma::{
    UserId,
    api::client::room::create_room::v3::{Request, RoomPreset},
    events::{
        InitialStateEvent,
        room::{
            encryption::RoomEncryptionEventContent,
            history_visibility::{HistoryVisibility, RoomHistoryVisibilityEventContent},
        },
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const ACCOUNT: &str = "The Matrix account changed. Reopen New room.";
const UNKNOWN: &str = "Creation unconfirmed. Check the room list before trying again.";
const BAD_ID: &str = "Use a full Matrix ID like @name:example.org.";

fn check_account(body: &Value, owner: &str, slot: Uuid) -> Result<()> {
    if body["account"] != owner || body["slot"] != slot.to_string() {
        return Err(ACCOUNT);
    }
    Ok(())
}

fn room_request(body: &Value, owner: &str) -> Result<Request> {
    let name = body["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() || name != safe_label(name) {
        return Err("Use a room name of 1 to 120 characters on one line.");
    }
    let users = body["invitees"].as_array().ok_or(BAD_ID)?;
    if users.len() > 50 {
        return Err("Choose up to 50 invitees.");
    }
    let mut request = private_room();
    request.name = Some(name.to_owned());
    for user in users {
        let raw = user.as_str().ok_or(BAD_ID)?;
        safe_id(raw)?;
        let id = UserId::parse(raw).map_err(|_| BAD_ID)?;
        if id.localpart().is_empty() || raw.contains(char::is_whitespace) {
            return Err(BAD_ID);
        }
        if raw == owner || request.invite.contains(&id) {
            return Err("Include each invitee once. You join as the creator.");
        }
        request.invite.push(id);
    }
    Ok(request)
}

fn private_room() -> Request {
    let mut request = Request::new();
    request.preset = Some(RoomPreset::PrivateChat);
    request.initial_state = vec![
        InitialStateEvent::with_empty_state_key(
            RoomEncryptionEventContent::with_recommended_defaults(),
        )
        .to_raw_any(),
        InitialStateEvent::with_empty_state_key(RoomHistoryVisibilityEventContent::new(
            HistoryVisibility::Joined,
        ))
        .to_raw_any(),
    ];
    request
}

fn direct_request(peer: &UserId) -> Request {
    let mut request = private_room();
    request.is_direct = true;
    request.invite.push(peer.to_owned());
    request
}

pub(super) async fn direct(desktop: &Desktop, peer: &UserId) -> Result<matrix_sdk::Room> {
    // Reuse the encrypted, invite-only preset. The SDK also updates m.direct.
    let room = desktop
        .client
        .create_room(direct_request(peer))
        .await
        .map_err(|_| UNKNOWN)?;
    if !room.encryption_state().is_encrypted() {
        return Err(UNKNOWN);
    }
    Ok(room)
}

pub(super) fn safe_id(id: &str) -> Result<()> {
    if id
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(BAD_ID);
    }
    Ok(())
}

pub(super) async fn handle(desktop: &Desktop, action: &str, body: &Value) -> Result<Value> {
    let client = &desktop.client;
    let owner = client.user_id().ok_or(ACCOUNT)?.as_str();
    check_account(body, owner, desktop.slot)?;
    match action {
        "room-search" => {
            let query = body["query"].as_str().unwrap_or_default().trim();
            if query.is_empty() || query.len() > 255 {
                return Err("Enter a name or Matrix ID.");
            }
            let response =
                tokio::time::timeout(Duration::from_secs(10), client.search_users(query, 8))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .ok_or("Directory unavailable. You can add a full Matrix ID.")?;
            let users: Vec<_> = response.results.into_iter()
                .filter(|u| u.user_id.as_str() != owner && safe_id(u.user_id.as_str()).is_ok())
                .take(8)
                .map(|u| json!({"id":u.user_id,"name":safe_label(u.display_name.as_deref().unwrap_or_default())}))
                .collect();
            Ok(json!({"users":users}))
        }
        "room-create" => {
            let request = room_request(body, owner)?;
            // SDK 0.20.1 persists the requested encryption before returning
            // and disables retries for this non-idempotent request. A raw
            // createRoom POST would leave us relying on a later server sync.
            match client.create_room(request).await {
                Ok(room) if room.encryption_state().is_encrypted() => {
                    Ok(json!({"room":room.room_id()}))
                }
                Ok(_) => Err(UNKNOWN),
                Err(e)
                    if e.as_client_api_error()
                        .is_some_and(|err| err.status_code.is_client_error()) =>
                {
                    Err("Homeserver declined room creation. Check invitees and room permissions.")
                }
                Err(_) => Err(UNKNOWN),
            }
        }
        _ => Err("Unknown room action."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "@owner:example.org";

    #[test]
    fn member_chat_invites_only_the_selected_id_with_encryption() {
        let peer = matrix_sdk::ruma::user_id!("@alex:example.org");
        let request = direct_request(peer);
        assert!(request.is_direct);
        assert_eq!(request.invite, [peer.to_owned()]);
        assert_eq!(request.preset, Some(RoomPreset::PrivateChat));
        assert!(request.name.is_none());
        let state = json!(request.initial_state);
        assert_eq!(state[0]["type"], "m.room.encryption");
        assert_eq!(state[1]["content"]["history_visibility"], "joined");
    }

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    async fn check_encryption_before_sync(client: &matrix_sdk::Client) -> Test {
        // The server returned just the ID. Check the live room and the state
        // a restarted client will load, without receiving any sync events.
        let id = matrix_sdk::ruma::room_id!("!countdown:example.org");
        let room = client
            .get_room(id)
            .ok_or("missing local room after creation")?;
        assert!(room.encryption_state().is_encrypted());
        let saved = client
            .state_store()
            .get_room_infos(&Default::default())
            .await?;
        assert!(
            saved
                .iter()
                .any(|info| { info.room_id() == id && info.encryption_state().is_encrypted() })
        );
        Ok(())
    }

    #[tokio::test]
    async fn search_then_create_once_even_if_the_server_drops_the_reply() -> Test {
        use matrix_sdk::{
            Client, authentication::matrix::MatrixSession, reqwest, ruma::api::MatrixVersion,
        };
        use tokio::{
            io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let client = Client::builder()
            .http_client(reqwest::Client::builder().no_proxy().build()?)
            .homeserver_url(format!("http://{}", listener.local_addr()?))
            .server_versions([MatrixVersion::V1_11])
            .build()
            .await?;
        let session: MatrixSession = serde_json::from_value(json!({
            "user_id":ME, "device_id":"FIXTURE", "access_token":"fixture"
        }))?;
        client.restore_session(session).await?;
        let desktop = Desktop {
            verification: crate::verification::Incoming::new(&client),
            client,
            slot: Uuid::nil(),
        };
        let user = async {
            let mut body = form();
            body["query"] = json!("Alex");
            let matches = handle(&desktop, "room-search", &body).await?;
            assert_eq!(
                matches,
                json!({"users":[{"id":"@friend:example.net","name":"Alex"}]})
            );
            let made = handle(&desktop, "room-create", &form()).await?;
            assert_eq!(made, json!({"room":"!countdown:example.org"}));
            check_encryption_before_sync(&desktop.client).await?;
            let mut another = form();
            another["name"] = json!("Lost reply");
            assert_eq!(
                handle(&desktop, "room-create", &another).await,
                Err(UNKNOWN)
            );
            Ok::<(), Box<dyn std::error::Error>>(())
        };
        let server = async {
            let mut index = 0;
            loop {
                let (socket, _) = if index == 3 {
                    match tokio::time::timeout(Duration::from_millis(250), listener.accept()).await
                    {
                        Ok(request) => request?,
                        Err(_) => break,
                    }
                } else {
                    listener.accept().await?
                };
                let mut stream = BufReader::new(socket);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if stream.read_line(&mut head).await? == 0 {
                        return Err("incomplete request".into());
                    }
                }
                let size = head
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .map_or(Ok(0), |(_, s)| s.trim().parse::<usize>())?;
                assert!(size < 1024 * 1024);
                let mut raw = vec![0; size];
                stream.read_exact(&mut raw).await?;
                let path = head.split_whitespace().nth(1).ok_or("no path")?;
                // Restoring an SDK session also schedules independent key
                // and capability requests. Only count the two form routes.
                let reply = if path.ends_with("/keys/upload") {
                    json!({"one_time_key_counts":{"signed_curve25519":50}})
                } else if path.ends_with("/user_directory/search") {
                    let body: Value = serde_json::from_slice(&raw)?;
                    assert!(head.starts_with("POST "));
                    assert_eq!(index, 0);
                    index += 1;
                    assert_eq!(body["search_term"], "Alex");
                    json!({"limited":false,"results":[{"user_id":ME},
                        {"user_id":"@friend:example.net","display_name":"Alex"}]})
                } else if path.ends_with("/createRoom") {
                    let body: Value = serde_json::from_slice(&raw)?;
                    assert!(head.starts_with("POST "));
                    assert!((1..=2).contains(&index), "unexpected createRoom");
                    assert_eq!(
                        body["name"],
                        if index == 1 {
                            "Countdown"
                        } else {
                            "Lost reply"
                        }
                    );
                    assert_eq!(body["preset"], "private_chat");
                    assert_eq!(body["invite"], form()["invitees"]);
                    assert_eq!(body["initial_state"][0]["type"], "m.room.encryption");
                    assert_eq!(
                        body["initial_state"][1]["content"]["history_visibility"],
                        "joined"
                    );
                    index += 1;
                    if index == 3 {
                        // Drop the connection after the POST was fully accepted.
                        drop(stream);
                        continue;
                    }
                    json!({"room_id":"!countdown:example.org"})
                } else {
                    json!({})
                }
                .to_string();
                let wire = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                stream.write_all(wire.as_bytes()).await?;
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        };
        tokio::time::timeout(Duration::from_secs(8), async {
            tokio::try_join!(server, user)
        })
        .await??;
        Ok(())
    }

    fn form() -> Value {
        json!({"name":" Countdown ", "account":ME, "slot":Uuid::nil(),
            "invitees":["@friend:example.net", "@assistant:example.org"]})
    }

    #[test]
    fn private_group_with_explicit_invitees_and_joined_history() -> Result<()> {
        let input = form();
        let req = room_request(&input, ME)?;
        assert_eq!(req.name.as_deref(), Some("Countdown"));
        assert!(!req.is_direct);
        assert_eq!(req.preset, Some(RoomPreset::PrivateChat));
        assert_eq!(json!(req.invite), input["invitees"]);
        let states = json!(req.initial_state);
        assert_eq!(states[0]["type"], "m.room.encryption");
        assert_eq!(states[0]["content"]["algorithm"], "m.megolm.v1.aes-sha2");
        assert_eq!(states[1]["type"], "m.room.history_visibility");
        assert_eq!(states[1]["content"]["history_visibility"], "joined");
        Ok(())
    }

    #[test]
    fn account_and_slot_must_still_match() {
        assert!(check_account(&form(), ME, Uuid::nil()).is_ok());
        assert!(check_account(&form(), "@other:example.org", Uuid::nil()).is_err());
        assert!(check_account(&form(), ME, Uuid::new_v4()).is_err());
    }

    #[test]
    fn never_drop_an_invalid_invitee_or_truncate_the_name() {
        let mut input = form();
        for bad in [
            json!(null),
            json!(["friend"]),
            json!(["@:example.org"]),
            json!([ME]),
            json!(["@one:example.net", "@one:example.net"]),
            json!(["@a b:example.org"]),
            json!(["@one:example.net", "not an ID"]),
        ] {
            input["invitees"] = bad;
            assert!(room_request(&input, ME).is_err());
        }
        input["invitees"] = json!([]);
        assert!(room_request(&input, ME).is_ok());
        for bad in [" ", "Name\nspoof", &"x".repeat(121)] {
            input["name"] = json!(bad);
            assert!(room_request(&input, ME).is_err());
        }
    }
}
