// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use matrix_sdk::ruma::{OwnedUserId, UserId};

fn target(body: &Value, b: &Binding) -> Result<OwnedUserId> {
    let id = body["sender"].as_str().ok_or(STALE)?;
    crate::create::safe_id(id)?;
    if body["key"] != b.draft_key().to_string()
        || body["room"] != b.room
        || !b.peer.is_empty()
        || id == b.owner
        || id.contains(char::is_whitespace)
    {
        return Err(CHANGED);
    }
    UserId::parse(id).map_err(|_| STALE)
}

async fn pending_invitation(client: &matrix_sdk::Client, peer: &UserId) -> bool {
    for room in client.invited_rooms() {
        if !room.is_space()
            && room.is_direct().await.unwrap_or(false)
            && room
                .invite_details()
                .await
                .is_ok_and(|i| i.inviter_id == peer)
        {
            return true;
        }
    }
    false
}

impl Live {
    pub(super) async fn member_chat(
        &mut self,
        index: usize,
        source: Room,
        body: &Value,
        deferred: &mut Option<Deferred>,
    ) -> Result<Value> {
        let b = &self.links[index].binding;
        let peer = target(body, b)?;
        // check() validated the source binding. Plain groups may have
        // no encryption event. No message is posted to the source.
        if self.feed.lock().map_err(|_| IO)?.offline {
            return Err(UNAVAILABLE);
        }
        let member = source
            .get_member(&peer)
            .await
            .map_err(|_| UNAVAILABLE)?
            .filter(|m| {
                m.membership() == &matrix_sdk::ruma::events::room::member::MembershipState::Join
            })
            .ok_or("This person is no longer a member of this room.")?;
        let client = &self.desktop.client;
        // A GroupMe ghost is not a standalone Matrix recipient. Even a
        // stale Create action must not invite it to a new Matrix room.
        let portal = if peer.localpart().starts_with("groupme_") {
            Some(
                crate::avatars::bridge_info(&source)
                    .await
                    .and_then(|b| b.portal)
                    .and_then(|p| p.direct(&peer))
                    .ok_or(
                        "Could not verify this GroupMe contact. Use your GroupMe bridge chat.",
                    )?,
            )
        } else {
            None
        };
        let mut candidates = if portal.is_some() {
            // A bridge-created DM may have no m.direct tag. Restrict the
            // search to joined rooms whose local state includes this peer.
            let mut rooms = Vec::new();
            for room in client.joined_rooms() {
                if !room.is_space()
                    && room.room_id() != source.room_id()
                    && room
                        .get_member_no_sync(&peer)
                        .await
                        .map_err(|_| UNAVAILABLE)?
                        .is_some()
                {
                    rooms.push(room);
                }
            }
            rooms
        } else {
            client.get_dm_rooms(&peer).collect::<Vec<_>>()
        };
        // The SDK may not have synced m.direct yet. Also consider DMs
        // previously bound to this peer on this account. Never infer a DM
        // from a named group's current head count.
        for link in &self.links {
            let known = &link.binding;
            if known.slot == b.slot
                && known.owner == b.owner
                && known.peer == peer.as_str()
                && !candidates
                    .iter()
                    .any(|r| r.room_id().as_str() == known.room)
                && let Ok(room) = room_for(&self.desktop, known)
            {
                candidates.push(room);
            }
        }
        candidates.sort_by_key(|r| {
            std::cmp::Reverse((r.encryption_state().is_encrypted(), r.recency_stamp()))
        });
        let mut selected = None;
        for room in candidates {
            if room.room_id() == source.room_id() || room.is_space() {
                continue;
            }
            let info = crate::avatars::bridge_info(&room).await;
            if info.as_ref().is_some_and(|i| i.group)
                || (portal.is_some() && info.and_then(|i| i.portal) != portal)
            {
                continue;
            }
            // A stale m.direct tag alone does not make a room private.
            match participants(&room).await {
                Ok((id, _)) if id == peer.as_str() => {
                    selected = Some(room);
                    break;
                }
                Err(UNAVAILABLE) => return Err(UNAVAILABLE),
                _ => {}
            }
        }
        let room = if let Some(room) = selected {
            room
        } else if pending_invitation(client, &peer).await {
            return Err(
                "This person already invited you. Open Matrix search to review the invitation.",
            );
        } else if let Some(route) = portal {
            let number = route.channel.strip_prefix("dm:").ok_or(STALE)?;
            return Ok(json!({"bot":route.bot,"command":format!("!gm pm {number}")}));
        } else if body["create"] == true {
            crate::create::direct(&self.desktop, &peer).await?
        } else {
            return Ok(json!({"confirm":true}));
        };
        let binding = Binding {
            slot: b.slot,
            owner: b.owner.clone(),
            room: room.room_id().to_string(),
            peer: peer.to_string(),
            label: safe_label(member.name()),
            key: Uuid::new_v4(),
            encrypted: room.encryption_state().is_encrypted(),
            allow_plain: false,
            draft_key: None,
        };
        // Bind with the expected peer even if sync is still catching up.
        // A failed recipient check must never fall back to opening a group.
        self.bind(binding, deferred).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires fresh localhost Synapse users and an empty temporary profile"]
    async fn member_to_encrypted_dm() -> std::result::Result<(), Box<dyn std::error::Error>> {
        exercise_card(false).await
    }

    #[tokio::test]
    #[ignore = "requires localhost Synapse users alice, groupmebot, groupme_456 and a fresh profile"]
    async fn groupme_member_to_existing_portal()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        exercise_card(true).await
    }

    async fn exercise_card(groupme: bool) -> std::result::Result<(), Box<dyn std::error::Error>> {
        use matrix_sdk::{Client, reqwest::Certificate, ruma::api::client::room::create_room};
        let root = std::path::PathBuf::from(std::env::var("CEREBRO_TEST_SYNAPSE")?);
        let profile = app_home()?.join("private-room");
        assert!(profile.starts_with(&root));
        assert!(!profile.exists());
        std::fs::create_dir_all(&profile)?;
        let fixture: Value = serde_json::from_slice(&std::fs::read(root.join("fixture.json"))?)?;
        let login = |name: &'static str| {
            let fixture = &fixture;
            let root = &root;
            async move {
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
                    .login_username(name, fixture[name].as_str().ok_or("fixture")?)
                    .await?;
                Ok::<_, Box<dyn std::error::Error>>(client)
            }
        };
        let alice = login("alice").await?;
        let bob = login(if groupme { "groupme_456" } else { "bob" }).await?;
        let peer = bob.user_id().ok_or("bob")?;
        let bot = if groupme {
            Some(login("groupmebot").await?)
        } else {
            None
        };
        let mut matching = None;
        let room = if let Some(service) = &bot {
            // Two portals with the same contact, no m.direct tag, distinct logins.
            let group = portal(service, &alice, &bob, "group:123", "a").await?;
            portal(service, &alice, &bob, "dm:456", "b").await?;
            group
        } else {
            let mut group = create_room::v3::Request::new();
            group.name = Some("Team".into());
            group.invite.push(peer.to_owned());
            let room = alice.create_room(group).await?;
            bob.join_room_by_id(room.room_id()).await?;
            room
        };
        let initial = alice.sync_once(Default::default()).await?;
        let desktop = Desktop {
            verification: crate::verification::Incoming::new(&alice),
            client: alice.clone(),
            slot: Uuid::new_v4(),
        };
        let b = Binding {
            slot: desktop.slot,
            room: room.room_id().to_string(),
            peer: String::new(),
            owner: alice.user_id().ok_or("alice")?.to_string(),
            key: Uuid::new_v4(),
            encrypted: false,
            allow_plain: false,
            label: "Team".into(),
            draft_key: None,
        };
        let mut body = json!({"key":b.key,"room":b.room,"sender":peer,"create":false});
        let mut live = Live::start(desktop, initial)?;
        live.links.push(Link {
            binding: b,
            primary: false,
        });
        let mut job = None;
        let before = alice.joined_rooms().len();
        if let Some(service) = &bot {
            // A stale Create action cannot make a local Matrix room.
            body["create"] = true.into();
            let answer = live.member_chat(0, room.clone(), &body, &mut job).await?;
            assert_eq!(answer["command"], "!gm pm 456");
            assert_eq!(answer["bot"], service.user_id().ok_or("bot")?.as_str());
            assert!(job.is_none());
            assert_eq!(alice.joined_rooms().len(), before);
            matching = Some(portal(service, &alice, &bob, "dm:456", "a").await?);
            alice.sync_once(Default::default()).await?;
        }
        let result = live.member_chat(0, room.clone(), &body, &mut job).await?;
        if let Some(portal) = matching {
            assert!(job.is_some());
            assert_eq!(live.links[1].binding.room, portal.room_id().as_str());
            assert_eq!(live.links[1].binding.peer, peer.as_str());
            assert_eq!(alice.joined_rooms().len(), before + 1);
            return Ok(());
        }
        assert_eq!(result["confirm"], true);
        assert!(job.is_none());
        assert_eq!(alice.joined_rooms().len(), before);
        body["create"] = true.into();
        live.member_chat(0, room.clone(), &body, &mut job).await?;
        assert!(job.take().is_some());
        let dm = &live.links[1].binding;
        assert_eq!(dm.peer, peer.as_str());
        assert!(dm.encrypted);
        assert_ne!(dm.room, room.room_id().as_str());
        let id = dm.room.clone();
        bob.sync_once(Default::default()).await?;
        assert!(pending_invitation(&bob, alice.user_id().ok_or("alice")?).await);
        assert!(!pending_invitation(&bob, peer).await);
        tokio::time::timeout(Duration::from_secs(8), async {
            while alice.get_dm_room(peer).is_none() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await?;
        live.member_chat(0, room, &body, &mut job).await?;
        assert!(job.is_some());
        assert_eq!(live.links.len(), 2);
        assert_eq!(live.links[1].binding.room, id);
        assert_eq!(alice.joined_rooms().len(), before + 1);
        Ok(())
    }

    async fn portal(
        bot: &matrix_sdk::Client,
        owner: &matrix_sdk::Client,
        ghost: &matrix_sdk::Client,
        channel: &str,
        receiver: &str,
    ) -> std::result::Result<Room, Box<dyn std::error::Error>> {
        let mut req = matrix_sdk::ruma::api::client::room::create_room::v3::Request::new();
        req.invite.push(owner.user_id().ok_or("owner")?.to_owned());
        req.invite.push(ghost.user_id().ok_or("ghost")?.to_owned());
        let room = bot.create_room(req).await?;
        let service = bot.user_id().ok_or("bot")?;
        room.send_state_event_raw(
            "io.element.functional_members",
            "",
            json!({"service_members":[service]}),
        )
        .await?;
        room.send_state_event_raw(
            "m.bridge",
            "groupme",
            json!({"bridgebot":service,"protocol":{"id":"groupme"},
                "channel":{"id":channel,"fi.mau.receiver":receiver}}),
        )
        .await?;
        ghost.join_room_by_id(room.room_id()).await?;
        Ok(owner.join_room_by_id(room.room_id()).await?)
    }

    #[test]
    fn card_is_scoped_to_the_group_and_current_draft() -> Result<()> {
        let mut b = Binding {
            slot: Uuid::new_v4(),
            room: "!group:example.org".into(),
            owner: "@owner:example.org".into(),
            peer: String::new(),
            label: String::new(),
            key: Uuid::new_v4(),
            draft_key: Some(Uuid::new_v4()),
            encrypted: true,
            allow_plain: false,
        };
        let mut body = json!({"key":b.draft_key(), "room":b.room, "sender":"@friend:example.org"});
        assert_eq!(target(&body, &b)?.as_str(), "@friend:example.org");
        for id in ["Friend", "@friend:\u{202e}example.org", &b.owner] {
            let mut changed = body.clone();
            changed["sender"] = json!(id);
            assert!(target(&changed, &b).is_err());
        }
        body["room"] = json!("!other:example.org");
        assert!(target(&body, &b).is_err());
        body["room"] = json!(b.room);
        b.peer = "@friend:example.org".into();
        assert!(target(&body, &b).is_err());
        b.peer.clear();
        body["key"] = json!(b.key);
        assert!(target(&body, &b).is_err());
        Ok(())
    }
}
