// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::SpaceError;
use matrix_sdk::{Client, RoomState, ruma::UserId};

/// m.direct is account data. It can lag behind membership, especially for an incoming DM.
/// Only the current private pair may supply a fallback when that index misses a room.
pub(super) async fn existing(
    client: &Client,
    user: &UserId,
    origin: Option<&str>,
) -> Result<Option<String>, SpaceError> {
    let mut indexed = client
        .get_dm_rooms(user)
        .filter(|room| !room.is_space() && room.active_members_count() <= 2)
        .map(|room| {
            let at = (*room)
                .latest_event()
                .timestamp()
                .map(|t| u64::from(t.0))
                .unwrap_or(0);
            (room.room_id().to_string(), at)
        })
        .collect::<Vec<_>>();
    if let Some(id) = origin
        && !indexed.iter().any(|(room, _)| room == id)
        && let Ok(room_id) = matrix_sdk::ruma::RoomId::parse(id)
        && let Some(room) = client.get_room(&room_id)
        && room.state() == RoomState::Joined
        && !room.is_space()
        && room.direct_targets_length() == 0
        && room.own_user_id() != user
        && private_pair(
            room.active_members_count(),
            room.is_public(),
            room.encryption_state().is_encrypted(),
        )
    {
        // A lazy-loaded member missing from the cache does not mean a new DM is needed.
        let peer = room
            .get_member(user)
            .await
            .map_err(|_| SpaceError::Unavailable)?;
        if peer.is_some_and(|member| {
            *member.membership() == matrix_sdk::ruma::events::room::member::MembershipState::Join
        }) {
            indexed.push((id.to_owned(), 0));
        }
    }
    Ok(preferred(indexed, origin))
}

fn private_pair(count: u64, public: Option<bool>, encrypted: bool) -> bool {
    count == 2 && public == Some(false) && encrypted
}

fn preferred(rooms: Vec<(String, u64)>, origin: Option<&str>) -> Option<String> {
    rooms
        .into_iter()
        .max_by_key(|(id, at)| (Some(id.as_str()) == origin, *at))
        .map(|r| r.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stay_in_the_original_dm_even_if_the_duplicate_is_newer() {
        let pair = vec![("old".into(), 10), ("new".into(), 20)];
        assert_eq!(preferred(pair.clone(), Some("old")).as_deref(), Some("old"));
        assert_eq!(
            preferred(pair.clone(), Some("unrelated")).as_deref(),
            Some("new")
        );
        assert_eq!(preferred(pair, None).as_deref(), Some("new"));
        assert!(preferred(vec![], Some("unrelated")).is_none());
    }

    #[test]
    fn only_an_encrypted_private_pair_can_replace_a_missing_direct_flag() {
        assert!(private_pair(2, Some(false), true));
        for count in [0, 1, 3, 10] {
            assert!(!private_pair(count, Some(false), true));
        }
        assert!(!private_pair(2, Some(true), true));
        assert!(!private_pair(2, None, true));
        assert!(!private_pair(2, Some(false), false));
    }
}
