// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared Matrix room state is visible to the homeserver even in encrypted rooms.
use crate::Result;
use matrix_sdk::{Room, ruma::events::StateEventType as Kind};
use serde_json::{Value, json};

const FORBIDDEN: &str = "You don't have permission to change this room setting.";
const FAILED: &str = "Could not update this room. Refresh to check its settings.";
const STALE: &str = "This setting changed. Reopen room settings before editing.";
const IMAGE: &str = "Choose a supported image up to 8 MiB and 4096 pixels per side.";

pub async fn joined_count(room: &Room) -> u64 {
    // A named room can omit the lazy sync summary entirely.
    let summary = room.joined_members_count();
    if summary > 0 && !room.are_members_synced() {
        return summary;
    }
    room.client()
        .state_store()
        .get_user_ids(room.room_id(), matrix_sdk::RoomMemberships::JOIN)
        .await
        .map_or(summary, |v| v.len() as u64)
}

pub async fn details(room: &Room) -> Value {
    let levels = room.power_levels().await.ok();
    let can = |kind| {
        levels
            .as_ref()
            .is_some_and(|p| p.user_can_send_state(room.own_user_id(), kind))
    };
    json!({
        "name":room.name().unwrap_or_default(), "topic":room.topic().unwrap_or_default(),
        "avatar":room.avatar_url(), "members":joined_count(room).await,
        "nameAllowed":can(Kind::RoomName),"topicAllowed":can(Kind::RoomTopic),
        "avatarAllowed":can(Kind::RoomAvatar)
    })
}

fn field(body: &Value, current: &Value) -> Result<Kind> {
    let key = body["field"].as_str().ok_or(STALE)?;
    let kind = match key {
        "name" => Kind::RoomName,
        "topic" => Kind::RoomTopic,
        "avatar" => Kind::RoomAvatar,
        _ => return Err(STALE),
    };
    if current[format!("{key}Allowed")] != true {
        return Err(FORBIDDEN);
    }
    if body.get("previous") != current.get(key) {
        return Err(STALE);
    }
    Ok(kind)
}

pub async fn update(room: &Room, body: &Value) -> Result<()> {
    let kind = field(body, &details(room).await)?;
    let value = || body["value"].as_str().ok_or(STALE);
    match kind {
        Kind::RoomName => {
            let name = value()?.trim();
            if name.is_empty() || name.len() > 255 || crate::history::safe_label(name) != name {
                return Err("Use a room name of 1 to 120 characters, up to 255 bytes.");
            }
            room.set_name(name.into()).await.map_err(|_| FAILED)?;
        }
        Kind::RoomTopic => {
            let topic = value()?;
            if topic.len() > 4096 {
                return Err("Use a topic up to 4096 bytes.");
            }
            room.set_room_topic(topic).await.map_err(|_| FAILED)?;
        }
        Kind::RoomAvatar if body["remove"] == true => {
            room.remove_avatar().await.map_err(|_| FAILED)?;
        }
        Kind::RoomAvatar => {
            let file = body["file"].clone();
            if file["bytes"].as_u64().is_none_or(|n| n > 8 * 1024 * 1024) {
                return Err(IMAGE);
            }
            // Decode with resource limits. Re-encode only the cropped pixels,
            // leaving the original file and its metadata on this computer.
            let png = tokio::task::spawn_blocking(move || {
                let (_, bytes) = crate::files::read(&file)?;
                crate::avatars::square_png(&bytes, 512).ok_or(IMAGE)
            })
            .await
            .map_err(|_| IMAGE)??;
            room.upload_avatar(&"image/png".parse().map_err(|_| IMAGE)?, png, None)
                .await
                .map_err(|_| FAILED)?;
        }
        _ => return Err(STALE),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mutations_require_permission_and_the_displayed_value() {
        let current = json!({"topic":"plan","topicAllowed":true,"name":"team","nameAllowed":false,
            "avatar":null,"avatarAllowed":true});
        let check = |v| field(&v, &current);
        assert_eq!(
            check(json!({"field":"name","previous":"team"})),
            Err(FORBIDDEN)
        );
        assert_eq!(check(json!({"field":"topic","previous":"old"})), Err(STALE));
        assert_eq!(check(json!({"field":"avatar"})), Err(STALE));
        assert_eq!(
            check(json!({"field":"topic","previous":"plan"})),
            Ok(Kind::RoomTopic)
        );
        assert_eq!(
            check(json!({"field":"avatar","previous":null})),
            Ok(Kind::RoomAvatar)
        );
        assert_eq!(
            check(json!({"field":"power_levels","previous":null})),
            Err(STALE)
        );
    }
}
