//! Observable room summaries driven by the SDK's unified sync service.

use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use matrix_sdk::{Room, ruma::RoomId};
use matrix_sdk_ui::room_list_service::filters;
use matrix_sdk_ui::sync_service::{State, SyncService};

use crate::auth::Account;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomSummary {
    pub channel_kind: crate::channels::ChannelKind,
    pub id: String,
    pub name: String,
    pub unread: u64,
    pub muted: bool,
    pub is_space: bool,
    pub topic: Option<String>,
    /// Only `true` once the SDK has confirmed `m.room.encryption`.
    pub encrypted: bool,
    pub direct: bool,
    pub partner: Option<String>,
    /// Display hint for bot chats created without an m.direct entry.
    /// This never establishes DM status, trust or permission to send.
    pub list_peer: Option<String>,
    /// Cached room profile for local search, including named DMs. Display only.
    pub peer_name: Option<String>,
    pub presence: Option<crate::presence::Presence>,
    /// `mxc://` room avatar, or the other participant's cached photo for a DM.
    pub avatar: Option<String>,
    /// Highlight (mention/keyword) count, shown as an accent badge.
    pub mentions: u64,
    /// Anyone can join; otherwise shown with a lock.
    pub public: bool,
    /// Tagged `m.favourite` (syncs across Matrix clients).
    pub favourite: bool,
    /// Archived: tagged `m.lowpriority`, which Element shows as Low priority.
    /// Exclusive with `favourite`; the SDK removes the other tag.
    pub archived: bool,
    pub pinned: usize,
    /// Server-provided activity ordering (sliding sync `bump_stamp`).
    pub recency: u64,
    /// Time of the SDK's latest timeline preview, including local echoes.
    pub latest_timestamp_ms: Option<u64>,
    /// Remote event observed alongside the unread counts, excluding local echoes.
    pub latest_event_id: Option<String>,
}

#[derive(Clone)]
pub struct RoomSnapshot {
    pub account_instance: u128,
    pub rooms: Vec<RoomSummary>,
    pub invites: Vec<crate::space_actions::Invite>,
    pub status: SyncStatus,
    pub notifications: crate::notifications::RulesSnapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyncStatus {
    Connecting,
    Syncing,
    Connected,
    Offline,
    Failed,
    Stopped,
}

/// A direct chat usually has no picture of its own; show the other person's,
/// as Element does. Heroes carry that avatar without a member-list fetch.
fn direct_partner_avatar(room: &Room) -> Option<String> {
    if room.direct_targets_length() == 0 {
        return None;
    }
    let info = room.clone_info();
    let heroes = info.heroes();
    let targets = room.direct_targets();
    let mut others = heroes
        .iter()
        .filter(|hero| hero.user_id.as_str() != room.own_user_id().as_str());
    others
        .clone()
        .find(|hero| {
            targets
                .iter()
                .any(|target| target.as_str() == hero.user_id.as_str())
        })
        .or_else(|| {
            let hero = others.next()?;
            others.next().is_none().then_some(hero)
        })
        .and_then(|hero| hero.avatar_url.as_ref())
        .map(|url| url.to_string())
}

// Project only changed SDK entries; the service owns membership, recency and sorting.
fn summary(room: Room) -> RoomSummary {
    let info = room.clone_info();
    let mut others = info.heroes().iter()
        .filter(|h| h.user_id.as_str() != room.own_user_id().as_str());
    let one_peer = others.next().filter(|_| others.next().is_none());
    let targets = room.direct_targets();
    let partner = (targets.len() == 1).then(|| targets.iter().next().unwrap().to_string());
    let peer = match &partner {
        Some(id) => info.heroes().iter().find(|h| h.user_id.as_str() == id),
        None => one_peer,
    };
    let peer_name = peer.and_then(|h| h.display_name.clone()).filter(|n| !n.trim().is_empty());
    RoomSummary {
        channel_kind: crate::channels::ChannelKind::of(&room),
        recency: room.recency_stamp().map(u64::from).unwrap_or(0),
        latest_timestamp_ms: (*room).latest_event().timestamp().map(|ts| u64::from(ts.0)),
        latest_event_id: match (*room).latest_event() {
            matrix_sdk::latest_events::LatestEventValue::Remote(event) => {
                event.event_id().map(|id| id.to_string())
            }
            _ => None,
        },
        id: room.room_id().to_string(),
        name: room
            .cached_display_name()
            .map(|name| name.to_string())
            .or_else(|| room.name())
            .filter(|name| !name.trim().is_empty() && name != room.room_id().as_str())
            .or_else(|| peer_name.clone())
            .or_else(|| partner.clone())
            .unwrap_or_else(|| room.room_id().to_string()),
        // Native sync may omit/lag the server total. Keep that total when it
        // is higher, and use SDK-computed notifications as a fallback; never
        // add per-thread summaries to it a second time.
        unread: room
            .unread_notification_counts()
            .notification_count
            .max(room.num_unread_notifications())
            .max(u64::from(room.is_marked_unread())),
        muted: false,
        is_space: room.is_space(),
        topic: room.topic().filter(|topic| !topic.trim().is_empty()),
        encrypted: room.encryption_state().is_encrypted(),
        direct: room.direct_targets_length() > 0,
        list_peer: one_peer.map(|h| h.user_id.to_string()),
        partner,
        peer_name,
        presence: None,
        avatar: room
            .avatar_url()
            .map(|url| url.to_string())
            .or_else(|| direct_partner_avatar(&room)),
        mentions: room.unread_notification_counts().highlight_count,
        public: room.is_public().unwrap_or(false),
        favourite: room.is_favourite(),
        archived: room.is_low_priority(),
        pinned: room.pinned_event_ids().map_or(0, |ids| ids.len()),
    }
}

/// Room avatars take precedence. Only use a participant photo for an
/// unambiguous one-person DM; group chats must not borrow an arbitrary face.
fn participant_avatar(
    partner: Option<&str>,
    own_user: &str,
    heroes: &[matrix_sdk::RoomHeroWithProfile],
) -> Option<String> {
    let mut others = heroes
        .iter()
        .filter(|hero| hero.user_id.as_str() != own_user);
    let hero = if let Some(partner) = partner {
        others.find(|hero| hero.user_id.as_str() == partner)?
    } else {
        let hero = others.next()?;
        if others.next().is_some() {
            return None;
        }
        hero
    };
    hero.avatar_url.as_ref().map(ToString::to_string)
}

// Dropping the UI subscription must stop both room and encryption sync tasks.
struct StopOnDrop(
    Arc<SyncService>,
    tokio::sync::watch::Sender<Option<Arc<SyncService>>>,
);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.1.send_replace(None);
        let service = self.0.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { service.stop().await });
        }
    }
}

pub(crate) struct RoomSyncLease {
    account: Account,
    rooms: Vec<matrix_sdk::ruma::OwnedRoomId>,
}
impl Drop for RoomSyncLease {
    fn drop(&mut self) {
        if let Ok(mut requests) = self.account.sync_requests.lock() {
            for id in &self.rooms {
                if let Some(count) = requests.get_mut(id) {
                    *count -= 1;
                    if *count == 0 {
                        requests.remove(id);
                    }
                }
            }
            self.account
                .sync_request_updates
                .send_replace(requests.keys().cloned().collect());
        }
    }
}

impl Account {
    /// Temporarily subscribe operations to the required SDK room state without changing
    /// the frontend selection. Overlapping operations share reference counts.
    pub(crate) async fn sync_rooms(
        &self,
        rooms: Vec<matrix_sdk::ruma::OwnedRoomId>,
    ) -> Result<RoomSyncLease, ()> {
        let rooms: Vec<_> = rooms
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        {
            let mut requests = self.sync_requests.lock().map_err(|_| ())?;
            for id in &rooms {
                *requests.entry(id.clone()).or_default() += 1;
            }
            self.sync_request_updates
                .send_replace(requests.keys().cloned().collect());
        }
        let lease = RoomSyncLease {
            account: self.clone(),
            rooms,
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            for id in &lease.rooms {
                let room = self.client.get_room(id).ok_or(())?;
                // Native sliding sync is intentionally partial: `sync_up()`
                // waits for all room state and cannot complete on this path.
                // Wait only for the SDK records needed for permissions/routing.
                loop {
                    if room.create_content().is_some()
                        && room.power_levels().await.is_ok()
                        && room
                            .get_member_no_sync(room.own_user_id())
                            .await
                            .ok()
                            .flatten()
                            .is_some()
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
            Ok::<_, ()>(())
        })
        .await
        .map_err(|_| ())??;
        Ok(lease)
    }

    pub fn room_updates(&self) -> impl Stream<Item = RoomSnapshot> + Send + 'static + use<> {
        let account = self.clone();
        async_stream::stream! {
            let mut session_state = account.session_state();
            let mut rooms = imbl::Vector::<RoomSummary>::new();
            let snapshot = |rooms: &imbl::Vector<RoomSummary>, status| RoomSnapshot {
                account_instance: account.instance_id(), rooms: rooms.iter().cloned().collect(), invites: Vec::new(), status,
                notifications: Default::default(),
            };
            if *session_state.borrow_and_update() != crate::auth::SessionState::Active {
                yield snapshot(&rooms, SyncStatus::Stopped);
                return;
            }
            yield snapshot(&rooms, SyncStatus::Connecting);
            let service = match SyncService::builder(account.client.clone())
                .with_offline_mode().build().await {
                Ok(service) => Arc::new(service),
                Err(_) => {
                    yield snapshot(&rooms, SyncStatus::Failed);
                    return;
                }
            };
            account.notification_service.send_replace(Some(service.clone()));
            let _cleanup = StopOnDrop(service.clone(), account.notification_service.clone());
            let mut state = Box::pin(service.state());
            let list = match service.room_list_service().all_rooms().await {
                Ok(list) => list,
                Err(_) => { yield snapshot(&rooms, SyncStatus::Failed); return; }
            };
            // No frontend list cap: the SDK still fetches sliding-sync pages.
            let (changes, controller) = list.entries_with_dynamic_adapters(usize::MAX);
            controller.set_filter(Box::new(filters::new_filter_joined()));
            let mut changes = Box::pin(changes);
            let mut selection = account.selected_room.subscribe();
            let mut all_updates = account.client.subscribe_to_all_room_updates();
            let mut requested = account.sync_request_updates.subscribe();
            let mut initial = requested.borrow_and_update().clone();
            initial.extend(selection.borrow_and_update().clone());
            let ids: Vec<_> = initial.iter().map(|id| id.as_ref()).collect();
            service.room_list_service().set_room_subscriptions(&ids).await;
            service.start().await;
            let mut status = SyncStatus::Syncing;
            let rules = account.notification_rules().await.ok();
            let mut rule_changes = rules.as_ref().map(|rules| rules.subscribe());
            let mut rule_snapshot = match &rules { Some(rules) => rules.snapshot().await, None => Default::default() };
            // The SDK stops for good after an error or termination; restart it
            // while the session is active, with capped exponential backoff.
            let mut restart: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
            let mut failures = 0u32;
            loop {
                let mut current = snapshot(&rooms, status);
                // A cached joined room may not be in this sliding-sync page yet.
                // Only extend the projection. The SDK diffs index the original vector.
                let mut listed: std::collections::HashSet<_> =
                    current.rooms.iter().map(|r| r.id.clone()).collect();
                for joined in account.client.joined_rooms() {
                    if listed.insert(joined.room_id().to_string()) {
                        current.rooms.push(summary(joined));
                    }
                }
                current.notifications = rule_snapshot.clone();
                for room in &mut current.rooms {
                    if room.direct && (room.avatar.is_none() || room.peer_name.is_none())
                        && let Ok(id) = RoomId::parse(&room.id)
                        && let Some(sdk_room) = account.client.get_room(&id) {
                        // In our SDK configuration heroes() reads cached sync
                        // data, without issuing profile requests per sidebar row.
                        let heroes = sdk_room.heroes().await;
                        if room.avatar.is_none() {
                            room.avatar = participant_avatar(
                                room.partner.as_deref(), sdk_room.own_user_id().as_str(), &heroes,
                            );
                        }
                        if let Some(id) = room.partner.as_deref().or(room.list_peer.as_deref())
                            && let Some(name) = heroes.iter().find(|h| h.user_id.as_str() == id)
                                .and_then(|h| h.display_name.as_deref()).filter(|n| !n.trim().is_empty())
                        {
                            room.peer_name = Some(name.to_owned());
                            if room.name == room.id || room.name == id {
                                room.name = name.to_owned();
                            }
                        }
                    }
                    room.muted = rule_snapshot.room_mode(&room.id) == crate::notifications::RoomMode::Mute;
                    if room.muted { room.unread = 0; }
                }
                current.invites = account.invites().await;
                yield current;
                tokio::select! {
                    _ = async { match &mut rule_changes { Some(changes) => { let _ = changes.recv().await; }, None => std::future::pending().await } } => {
                        if let Some(rules) = &rules { rule_snapshot = rules.snapshot().await; }
                    }
                    change = all_updates.recv() => {
                        let changed = match change {
                            Ok(change) => Some(change.iter_all_room_ids().map(|id| id.to_string()).collect::<std::collections::HashSet<_>>()),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => None,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                tracing::warn!(name: "room_stream_end_room_updates_closed", rooms = rooms.len());
                                break;
                            }
                        };
                        // Entry identities/order may be unchanged while SDK
                        // unread/profile state changes behind their handles.
                        for cached in rooms.iter_mut() {
                            if changed.as_ref().is_none_or(|ids| ids.contains(&cached.id))
                                && let Ok(id) = RoomId::parse(&cached.id)
                                && let Some(room) = account.client.get_room(&id) {
                                    *cached = summary(room);
                                }
                        }
                    }
                    _ = session_state.changed() => {
                        let now = *session_state.borrow_and_update();
                        match now {
                            crate::auth::SessionState::Active => tracing::info!(name: "session_state_active", active = true),
                            crate::auth::SessionState::SoftLoggedOut => tracing::warn!(name: "session_state_soft_logged_out", active = false),
                            crate::auth::SessionState::HardLoggedOut => tracing::warn!(name: "session_state_hard_logged_out", active = false),
                        }
                        if now != crate::auth::SessionState::Active {
                            service.stop().await;
                            yield snapshot(&rooms, SyncStatus::Stopped);
                            tracing::warn!(name: "room_stream_end_session_inactive", rooms = rooms.len());
                            break;
                        }
                    }
                    result = selection.changed() => {
                        if result.is_err() {
                            tracing::warn!(name: "room_stream_end_selection_closed", rooms = rooms.len());
                            break;
                        }
                        let selected = selection.borrow_and_update().clone();
                        let mut subscriptions = requested.borrow().clone(); subscriptions.extend(selected);
                        let ids: Vec<_> = subscriptions.iter().map(|id| id.as_ref()).collect();
                        service.room_list_service().set_room_subscriptions(&ids).await;
                    }
                    change = requested.changed() => {
                        if change.is_err() {
                            tracing::warn!(name: "room_stream_end_subscriptions_closed", rooms = rooms.len());
                            break;
                        }
                        let mut subscriptions = requested.borrow_and_update().clone(); subscriptions.extend(selection.borrow().clone());
                        let ids: Vec<_> = subscriptions.iter().map(|id| id.as_ref()).collect();
                        service.room_list_service().set_room_subscriptions(&ids).await;
                    }
                    next = state.next() => {
                        status = match next {
                            Some(State::Running) => {
                                tracing::info!(name: "sync_state_running", failures, rooms = rooms.len());
                                failures = 0; restart = None;
                                // Back online: let the send queue resume whatever was
                                // queued while offline (it disables itself on errors).
                                account.client.send_queue().set_enabled(true).await;
                                SyncStatus::Connected
                            }
                            Some(State::Offline) => {
                                tracing::info!(name: "sync_state_offline", failures, rooms = rooms.len());
                                SyncStatus::Offline
                            }
                            Some(state @ (State::Error(_) | State::Idle | State::Terminated)) => {
                                if restart.is_none() {
                                    let delay = restart_delay(failures);
                                    let (failures_now, delay_ms, rooms_now) = (failures, delay.as_millis() as u64, rooms.len());
                                    // Only the variant is logged (as the event name): SDK error text can carry server bodies.
                                    match state {
                                        State::Error(_) => tracing::warn!(name: "sync_restart_scheduled_error", failures = failures_now, delay_ms, rooms = rooms_now),
                                        State::Idle => tracing::warn!(name: "sync_restart_scheduled_idle", failures = failures_now, delay_ms, rooms = rooms_now),
                                        _ => tracing::warn!(name: "sync_restart_scheduled_terminated", failures = failures_now, delay_ms, rooms = rooms_now),
                                    }
                                    restart = Some(Box::pin(tokio::time::sleep(delay)));
                                    failures = failures.saturating_add(1);
                                }
                                SyncStatus::Offline
                            }
                            None => {
                                tracing::warn!(name: "room_stream_end_sync_state_closed", rooms = rooms.len());
                                break;
                            }
                        };
                    }
                    _ = async { match &mut restart { Some(sleep) => sleep.as_mut().await, None => std::future::pending().await } } => {
                        restart = None;
                        status = SyncStatus::Connecting;
                        tracing::info!(name: "sync_restart", failures, rooms = rooms.len());
                        service.start().await;
                    }
                    next = changes.next() => {
                        let Some(diffs) = next else {
                            tracing::warn!(name: "room_stream_end_room_list_closed", rooms = rooms.len());
                            break;
                        };
                        for diff in diffs { diff.map(|entry| summary(entry.into_inner())).apply(&mut rooms); }
                    }

                }
            }
        }
    }
}

/// 1 s, doubling up to 60 s.
fn restart_delay(failures: u32) -> std::time::Duration {
    std::time::Duration::from_secs(1u64 << failures.min(6)).min(std::time::Duration::from_secs(60))
}

impl Account {
    /// Set or clear the `m.favourite` tag; the room list updates through sync.
    pub async fn set_favourite(&self, room_id: &str, favourite: bool) -> Result<(), RoomError> {
        let room = matrix_sdk::ruma::RoomId::parse(room_id)
            .ok()
            .and_then(|id| self.client.get_room(&id))
            .ok_or(RoomError::Unavailable)?;
        room.set_is_favourite(favourite, None)
            .await
            .map_err(|_| RoomError::Tag)
    }
    /// Archive (tag `m.lowpriority`) or restore a room; archiving clears
    /// `m.favourite`. The room list updates through sync.
    pub async fn set_archived(&self, room_id: &str, archived: bool) -> Result<(), RoomError> {
        let room = matrix_sdk::ruma::RoomId::parse(room_id)
            .ok()
            .and_then(|id| self.client.get_room(&id))
            .ok_or(RoomError::Unavailable)?;
        room.set_is_low_priority(archived, None)
            .await
            .map_err(|_| RoomError::Tag)
    }
    /// Set or clear the manual unread marker (`m.marked_unread`).
    pub async fn set_unread(&self, room_id: &str, unread: bool) -> Result<(), RoomError> {
        let room = matrix_sdk::ruma::RoomId::parse(room_id)
            .ok()
            .and_then(|id| self.client.get_room(&id))
            .ok_or(RoomError::Unavailable)?;
        room.set_unread_flag(unread)
            .await
            .map_err(|_| RoomError::Tag)
    }

    pub async fn add_user_tag(&self, id: &str, label: &str) -> Result<(), RoomError> {
        use matrix_sdk::ruma::events::tag::{TagInfo, TagName};
        let name = label.trim().trim_start_matches("u.");
        if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
            return Err(RoomError::Tag);
        }
        let id = RoomId::parse(id).map_err(|_|RoomError::Unavailable)?;
        let room = self.client.get_room(&id).ok_or(RoomError::Unavailable)?;
        room.set_tag(TagName::from(format!("u.{name}")),TagInfo::new())
            .await.map(|_|()).map_err(|_|RoomError::Tag)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RoomError {
    #[error("room_unavailable")]
    Unavailable,
    #[error("room_tag_failed")]
    Tag,
    #[error("room_receipt_failed")]
    Receipt,
}

#[cfg(test)]
mod restart_tests {
    use super::{participant_avatar, restart_delay};
    use std::time::Duration;

    fn hero(user: &str, avatar: Option<&str>) -> matrix_sdk::RoomHeroWithProfile {
        matrix_sdk::RoomHeroWithProfile {
            user_id: matrix_sdk::ruma::UserId::parse(user).unwrap(),
            display_name: None,
            avatar_url: avatar.map(Into::into),
        }
    }

    #[test]
    fn dm_avatar_uses_the_partner_and_never_own_or_ambiguous_photos() {
        let own = "@me:example.org";
        let partner = "@other:example.org";
        let photo = "mxc://example.org/partner";
        let mut heroes = vec![
            hero(own, Some("mxc://example.org/own")),
            hero(partner, Some(photo)),
        ];
        assert_eq!(
            participant_avatar(Some(partner), own, &heroes).as_deref(),
            Some(photo)
        );
        assert_eq!(
            participant_avatar(None, own, &heroes).as_deref(),
            Some(photo)
        );
        heroes.push(hero("@third:example.org", Some("mxc://example.org/third")));
        assert!(participant_avatar(None, own, &heroes).is_none());
        assert_eq!(
            participant_avatar(Some(partner), own, &heroes).as_deref(),
            Some(photo)
        );
        assert!(participant_avatar(Some("@absent:example.org"), own, &heroes).is_none());
        assert!(participant_avatar(None, own, &[hero(own, Some(photo))]).is_none());
        assert!(participant_avatar(Some(partner), own, &[hero(partner, None)]).is_none());
    }

    #[test]
    fn sync_restart_backs_off_exponentially_and_caps() {
        let delays: Vec<_> = (0..9).map(restart_delay).collect();
        assert_eq!(delays[0], Duration::from_secs(1));
        assert_eq!(delays[1], Duration::from_secs(2));
        assert_eq!(delays[5], Duration::from_secs(32));
        assert!(delays[6..].iter().all(|d| *d == Duration::from_secs(60)));
        assert_eq!(restart_delay(u32::MAX), Duration::from_secs(60));
    }
}
