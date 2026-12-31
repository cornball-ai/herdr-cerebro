// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Room and sender images. No network or image decoding on the panel's request path.
//! Bounded decoding and thumbnail requests from Cerebro2 matrix/core/avatars.rs.
use crate::{ensure, speakers::Speakers, write};
use matrix_sdk::{
    Room,
    ruma::{OwnedMxcUri, UserId, events::StateEventType},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

// Loading all sidebar entries at startup must leave room for visible
// authors. Keep four jobs overall without queueing old history windows.
struct Fetches {
    profiles: tokio::sync::Semaphore,
    portraits: tokio::sync::Semaphore,
}
impl Fetches {
    const fn new() -> Self {
        Self {
            profiles: tokio::sync::Semaphore::const_new(2),
            portraits: tokio::sync::Semaphore::const_new(2),
        }
    }
}
static FETCHES: Fetches = Fetches::new();
pub(crate) use cerebro_core::images::square_png;

// Identify the local Matrix account, including in federated rooms. Only
// expose known badge names to the sidebar, never an account ID or host URL.
pub fn server_badge(owner: &UserId, cornball_logo: bool) -> Option<&'static str> {
    let host = owner.server_name().host();
    if host.eq_ignore_ascii_case("matrix.org") {
        Some("matrix.org")
    } else if cornball_logo && host.eq_ignore_ascii_case("cornball.ai") {
        Some("cornball.ai")
    } else {
        None
    }
}

// No in-memory references survive a worker restart. Leave recent images
// available for the last desktop snapshot. Only prune our own cache names.
pub(crate) fn prune(dir: &Path, now: std::time::SystemTime) {
    const MONTH: Duration = Duration::from_secs(30 * 24 * 60 * 60);
    if dir.is_symlink() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|s| s.strip_suffix(".png")) else {
            continue;
        };
        if stem.len() == 16
            && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && let Ok(meta) = entry.metadata()
            && meta.is_file()
            && let Ok(modified) = meta.modified()
            && now.duration_since(modified).is_ok_and(|age| age >= MONTH)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// Refresh a reused name at most once a day. Replace old files atomically
// rather than following links or touching another inode's timestamp.
fn cache_png(file: &Path, png: &[u8]) -> crate::Result<()> {
    let recent = file.symlink_metadata().is_ok_and(|meta| {
        meta.is_file()
            && meta
                .modified()
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age < Duration::from_secs(86400))
    });
    if !recent {
        write(file, png, 0o600)?;
    }
    Ok(())
}

async fn thumbnail(room: &Room, dir: &Path, url: Option<OwnedMxcUri>) -> Option<String> {
    let uri = url.filter(|u| u.is_valid())?;
    let bytes = crate::media::avatar_thumbnail(&room.client(), uri).await?;
    let directory = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        let png = square_png(&bytes, 80)?;
        // Content names allow GPUI to keep the old image until a new one exists.
        let mut hash = DefaultHasher::new();
        png.hash(&mut hash);
        let name = format!("{:016x}.png", hash.finish());
        ensure(&directory).ok()?;
        let file = directory.join(&name);
        cache_png(&file, &png).ok()?;
        Some(name)
    })
    .await
    .ok()?
}

// Resolve the member's room-specific URI afresh with each history window.
// Cache by immutable MXC URI within one account, never by name or user ID.
pub(crate) type Senders = Vec<(String, OwnedMxcUri)>;

struct Photo {
    result: Arc<OnceLock<Option<Portrait>>>,
    requested: Instant,
}

// Each entry owns its file. Gallery removes interrupted workers' previews at startup.
struct Portrait(PathBuf);

impl Drop for Portrait {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn portrait(directory: PathBuf, bytes: Vec<u8>) -> Option<Portrait> {
    let file = directory.join(format!("{}.png", Uuid::new_v4()));
    write(&file, &square_png(&bytes, 80)?, 0o600).ok()?;
    Some(Portrait(file))
}

#[derive(Default)]
pub(crate) struct MemberPhotos(HashMap<OwnedMxcUri, Photo>);

impl MemberPhotos {
    pub fn snapshot(&mut self, room: &Room, dir: &Path, senders: &Senders) -> Value {
        self.0.retain(|_, photo| {
            !matches!(photo.result.get(), Some(None))
                || photo.requested.elapsed() < Duration::from_secs(300)
        });
        for (_, uri) in senders {
            if self.0.contains_key(uri) {
                continue;
            }
            // A later panel poll picks up any remaining senders, without
            // leaving a queue of stale requests when the user changes rooms.
            let Ok(permit) = FETCHES.portraits.try_acquire() else {
                break;
            };
            if self.0.len() >= 512
                && let Some(oldest) = self
                    .0
                    .iter()
                    .min_by_key(|(_, p)| p.requested)
                    .map(|(key, _)| key.clone())
            {
                self.0.remove(&oldest);
            }
            let result = Arc::new(OnceLock::new());
            self.0.insert(
                uri.clone(),
                Photo {
                    result: result.clone(),
                    requested: Instant::now(),
                },
            );
            let client = room.client();
            let uri = uri.clone();
            let directory = dir.join("previews");
            tokio::spawn(async move {
                let _permit = permit;
                let file = match crate::media::avatar_thumbnail(&client, uri).await {
                    Some(bytes) => tokio::task::spawn_blocking(move || portrait(directory, bytes))
                        .await
                        .ok()
                        .flatten(),
                    None => None,
                };
                let _ = result.set(file);
            });
        }
        self.ready(senders)
    }

    fn ready(&self, senders: &Senders) -> Value {
        let mut photos = json!({});
        for (sender, uri) in senders {
            if let Some(Some(file)) = self.0.get(uri).and_then(|photo| photo.result.get()) {
                photos[sender] = json!(file.0.file_name().and_then(|name| name.to_str()));
            }
        }
        photos
    }
}

// These labels describe origin only. They never grant send or verification rights.
pub(crate) struct Bridge {
    source: String,
    badge: Option<OwnedMxcUri>,
    pub group: bool,
    pub groupme: Option<(String, String)>,
    pub portal: Option<GroupMePortal>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct GroupMePortal {
    pub bot: String,
    pub channel: String,
    pub receiver: Option<String>,
}

impl GroupMePortal {
    // The default mautrix-groupme namespace represents a numeric contact.
    // Use it to narrow DM lookup only. The caller still checks membership.
    pub fn direct(self, peer: &UserId) -> Option<Self> {
        let bot = UserId::parse(&self.bot).ok()?;
        let number = peer.localpart().strip_prefix("groupme_")?;
        if !self.channel.starts_with("group:")
            || bot.server_name() != peer.server_name()
            || service_source(&bot) != Some("GroupMe")
            || !numeric_id(number)
        {
            return None;
        }
        Some(Self {
            channel: format!("dm:{number}"),
            ..self
        })
    }
}

fn numeric_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn bridge(event: &Value) -> Option<Bridge> {
    let c = &event["content"];
    let bot = c["bridgebot"].as_str()?;
    if event["sender"] != bot
        || UserId::parse(bot).is_err()
        || c["channel"]["id"].as_str().is_none_or(str::is_empty)
    {
        return None;
    }
    let protocol = &c["protocol"];
    let id = protocol["id"].as_str()?;
    if id.is_empty()
        || id.len() > 40
        || !id
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"._-".contains(&v))
    {
        return None;
    }
    let short = id.rsplit('.').next()?.to_ascii_lowercase();
    let source = match short.as_str() {
        "whatsapp" | "mautrix-whatsapp" => "WhatsApp".to_owned(),
        "groupme" | "mautrix-groupme" => "GroupMe".to_owned(),
        _ => {
            let mut label = id.to_string();
            label[..1].make_ascii_uppercase();
            label
        }
    };
    let channel = &c["channel"];
    // mautrix v2 puts the group type in the portal ID. A quiet group
    // can look like a DM until the other members finish syncing.
    let id = channel["id"].as_str()?;
    let portal = (source == "GroupMe"
        && id
            .split_once(':')
            .is_some_and(|(kind, n)| matches!(kind, "group" | "dm") && numeric_id(n)))
    .then(|| GroupMePortal {
        bot: bot.to_owned(),
        channel: id.to_owned(),
        receiver: channel["fi.mau.receiver"].as_str().map(str::to_owned),
    });
    let groupme = portal
        .as_ref()
        .filter(|_| id.starts_with("group:"))
        .map(|_| {
            (
                id.to_owned(),
                crate::history::safe_label(channel["displayname"].as_str().unwrap_or_default()),
            )
        });
    let group = groupme.is_some()
        || matches!(
            channel["room_type"].as_str(),
            Some("group" | "group_chat" | "channel")
        )
        || (source == "WhatsApp" && channel["id"].as_str()?.ends_with("@g.us"));
    let badge = protocol["avatar_url"]
        .as_str()
        .or_else(|| c["network"]["avatar_url"].as_str())
        .filter(|s| s.starts_with("mxc://"))
        .map(OwnedMxcUri::from);
    Some(Bridge {
        source,
        badge,
        group,
        groupme,
        portal,
    })
}

pub(crate) async fn bridge_info(room: &Room) -> Option<Bridge> {
    for kind in ["m.bridge", "uk.half-shot.bridge"] {
        if let Ok(events) = room.get_state_events(StateEventType::from(kind)).await {
            for event in events {
                if let Ok(state) = serde_json::to_value(event)
                    && let Some(info) = bridge(&state)
                {
                    return Some(info);
                }
            }
        }
    }
    None
}

// Some bridges advertise only a service member or omit the protocol image.
// Use the designated service's avatar for display, never for access decisions.
fn service_source(id: &UserId) -> Option<&'static str> {
    match id.localpart().to_ascii_lowercase().as_str() {
        "whatsappbot" | "whatsapp_bot" | "mautrix_whatsapp" | "mautrix-whatsapp" => {
            Some("WhatsApp")
        }
        "groupmebot" | "groupme_bot" | "mautrix_groupme" | "mautrix-groupme" => Some("GroupMe"),
        _ => None,
    }
}

async fn service_badge(room: &Room, mut info: Option<Bridge>) -> Option<Bridge> {
    if info.as_ref().is_some_and(|i| i.badge.is_some()) {
        return info;
    }
    let Some(services) = room.service_members() else {
        return info;
    };
    for id in services {
        let Some(source) = service_source(&id) else {
            continue;
        };
        if info.as_ref().is_some_and(|i| i.source != source) {
            continue;
        }
        if let Ok(Some(member)) = room.get_member_no_sync(&id).await {
            return Some(Bridge {
                source: source.into(),
                badge: member.avatar_url().map(ToOwned::to_owned),
                group: info.as_ref().is_some_and(|i| i.group),
                portal: info.as_mut().and_then(|i| i.portal.take()),
                groupme: info.and_then(|i| i.groupme),
            });
        }
    }
    info
}

async fn profile(room: Room, peer: String, dir: PathBuf) -> Value {
    let Ok(_permit) = FETCHES.profiles.acquire().await else {
        return Value::Null;
    };
    let info = service_badge(&room, bridge_info(&room).await).await;
    let photo = room.avatar_url();
    let personal = if !peer.is_empty()
        && (room.active_members_count() <= 2
            || (info.is_some() && room.active_members_count() == 3))
        && let Ok(user) = UserId::parse(&peer)
    {
        room.get_member_no_sync(&user)
            .await
            .ok()
            .flatten()
            .and_then(|member| member.avatar_url().map(ToOwned::to_owned))
    } else {
        None
    };
    let (source, badge) = if let Some(info) = info {
        (info.source, info.badge)
    } else if !peer.is_empty()
        && peer != room.own_user_id().as_str()
        && Speakers::in_room(&room, room.encryption_state().is_encrypted(), &peer)
            .await
            .is_source_bot(&peer)
    {
        ("Bot".into(), personal.clone())
    } else {
        ("Matrix".into(), None)
    };
    let main = photo.or(personal).filter(|p| Some(p) != badge.as_ref());
    let (face, small) = tokio::join!(thumbnail(&room, &dir, main), thumbnail(&room, &dir, badge));
    json!({"photo":face,"badge":small,"source":source})
}

struct Entry {
    data: Value,
    next: Instant,
    avatar: Option<OwnedMxcUri>,
}

#[derive(Default)]
pub struct Avatars(Mutex<HashMap<Uuid, Entry>>);
impl Avatars {
    pub fn invalidate(&self, key: Uuid) {
        if let Ok(mut cache) = self.0.lock() {
            cache.remove(&key);
        }
    }

    pub fn lookup(self: &Arc<Self>, room: &Room, peer: &str, key: Uuid, dir: &Path) -> Value {
        let Ok(mut cache) = self.0.lock() else {
            return Value::Null;
        };
        let now = Instant::now();
        let avatar = room.avatar_url();
        let entry = cache.entry(key).or_insert_with(|| Entry {
            data: json!({"source":"Matrix"}),
            next: now,
            avatar: None,
        });
        if entry.next <= now || entry.avatar != avatar {
            entry.avatar = avatar;
            entry.next = now + Duration::from_secs(300);
            let deadline = entry.next;
            let cache = Arc::clone(self);
            let task = profile(room.clone(), peer.to_owned(), dir.join("avatars"));
            tokio::spawn(async move {
                let data = task.await;
                if let Ok(mut cache) = cache.0.lock()
                    && let Some(entry) = cache.get_mut(&key)
                    && entry.next == deadline
                {
                    entry.data = data;
                }
            });
        }
        entry.data.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_only_stale_cache_files() -> Result<(), Box<dyn std::error::Error>> {
        use std::fs;
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let old = root.join("0123456789abcdef.png");
        let keep = root.join("custom.png");
        fs::write(&old, b"image")?;
        fs::write(&keep, b"other")?;
        let now = fs::metadata(&old)?.modified()?;
        let later = now + Duration::from_secs(31 * 86400);
        prune(&root, now);
        #[cfg(unix)]
        {
            let alias = root.with_extension("link");
            std::os::unix::fs::symlink(&keep, root.join("fedcba9876543210.png"))?;
            std::os::unix::fs::symlink(&root, &alias)?;
            prune(&alias, later);
            fs::remove_file(alias)?;
        }
        assert!(old.exists());
        prune(&root, later);
        assert!(!old.exists() && keep.exists());
        #[cfg(unix)]
        assert!(root.join("fedcba9876543210.png").is_symlink());
        fs::write(&old, b"image")?;
        fs::File::options()
            .write(true)
            .open(&old)?
            .set_modified(std::time::UNIX_EPOCH)?;
        cache_png(&old, b"image")?;
        prune(&root, now);
        assert!(old.exists(), "a recently reused image was pruned");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn busy_sidebar_leaves_permits_for_visible_authors() {
        let jobs = Fetches::new();
        let _first = jobs.profiles.try_acquire().ok();
        let _second = jobs.profiles.try_acquire().ok();
        assert!(jobs.profiles.try_acquire().is_err());
        assert!(jobs.portraits.try_acquire().is_ok());
    }

    #[test]
    fn show_only_finished_thumbnails_for_the_current_room() -> Result<(), Box<dyn std::error::Error>>
    {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut input = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(120, 90).write_to(&mut input, image::ImageFormat::Png)?;
        std::fs::create_dir(&root)?;
        let photo = portrait(root.clone(), input.into_inner()).ok_or("no thumbnail")?;
        let name = photo
            .0
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("no name")?
            .to_owned();
        assert_eq!(image::image_dimensions(root.join(&name))?, (80, 80));
        assert_eq!(name.len(), 40);
        let mut photos = MemberPhotos::default();
        let author = "@bridge_member:example.org".to_owned();
        let uri = OwnedMxcUri::from("mxc://example.org/one");
        let result = Arc::new(OnceLock::new());
        photos.0.insert(
            uri.clone(),
            Photo {
                result: result.clone(),
                requested: Instant::now(),
            },
        );
        let page = vec![(author.clone(), uri)];
        assert_eq!(photos.ready(&page), json!({}));
        assert!(result.set(Some(photo)).is_ok());
        assert_eq!(photos.ready(&page), json!({author.clone():name}));
        assert_eq!(
            photos.ready(&vec![(author, OwnedMxcUri::from("mxc://example.org/two"))]),
            json!({})
        );
        drop(result);
        drop(photos);
        assert!(!root.join(name).exists());
        std::fs::remove_dir(root)?;
        Ok(())
    }

    #[test]
    fn server_badge_matches_the_account_domain() -> Result<(), Box<dyn std::error::Error>> {
        for (mxid, expected) in [
            ("@a:matrix.org", Some("matrix.org")),
            ("@b:cornball.ai", Some("cornball.ai")),
            ("@c:cornball.ai:8448", Some("cornball.ai")),
            ("@matrix.org:elsewhere.invalid", None),
            ("@d:matrix.org.example", None),
            ("@e:other.cornball.ai", None),
        ] {
            let owner = UserId::parse(mxid)?;
            assert_eq!(server_badge(&owner, true), expected);
            assert_eq!(
                server_badge(&owner, false),
                expected.filter(|s| *s == "matrix.org")
            );
        }
        Ok(())
    }
    #[test]
    fn only_recognized_service_ids_supply_missing_protocol_badges()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            service_source(&UserId::parse("@whatsappbot:example.org")?),
            Some("WhatsApp")
        );
        assert_eq!(
            service_source(&UserId::parse("@other_whatsappbot:example.org")?),
            None
        );
        Ok(())
    }

    #[test]
    fn whatsapp_group_uses_the_protocol_even_without_a_thumbnail() {
        let mut event = json!({"sender":"@wa:example.org","content":{"bridgebot":"@wa:example.org",
            "protocol":{"id":"fi.mau.whatsapp"},"channel":{"id":"123@g.us"}}});
        assert!(
            bridge(&event).is_some_and(|b| b.group && b.source == "WhatsApp" && b.badge.is_none())
        );
        event["content"]["channel"]["id"] = "123@s.whatsapp.net".into();
        assert!(bridge(&event).is_some_and(|b| !b.group));
    }

    #[test]
    fn groupme_dms_match_only_the_right_service_contact_and_account() -> Result<(), &'static str> {
        let mut event = json!({"sender":"@groupmebot:example.org","content":{
            "bridgebot":"@groupmebot:example.org","protocol":{"id":"groupme"},
            "channel":{"id":"group:123","fi.mau.receiver":"a"}}});
        let route = |id: &str| bridge(&event)?.portal?.direct(&UserId::parse(id).ok()?);
        for id in [
            "@groupme_123:other.org",
            "@groupme_1x:example.org",
            "@lee:example.org",
        ] {
            assert!(route(id).is_none());
        }
        let target = route("@groupme_456:example.org").ok_or("missing route")?;
        assert_eq!(target.channel, "dm:456");
        event["content"]["channel"]["id"] = "dm:456".into();
        assert_eq!(
            bridge(&event).ok_or("missing DM")?.portal.as_ref(),
            Some(&target)
        );
        event["content"]["channel"]["fi.mau.receiver"] = "b".into();
        assert_ne!(
            bridge(&event).ok_or("missing DM")?.portal.as_ref(),
            Some(&target)
        );
        Ok(())
    }

    #[test]
    fn groupme_groups_have_searchable_portal_ids_and_names() {
        let mut event = json!({"sender":"@gm:example.org","content":{
            "bridgebot":"@gm:example.org","protocol":{"id":"groupme"},
            "channel":{"displayname":"Book Club","id":"group:123","receiver":"private"}}});
        assert!(bridge(&event).is_some_and(
            |b| b.group && b.groupme == Some(("group:123".into(), "Book Club".into()))
        ));
        for invalid in ["dm:123", "group:", "group:42/path"] {
            event["content"]["channel"]["id"] = invalid.into();
            assert!(bridge(&event).is_some_and(|b| !b.group && b.groupme.is_none()));
        }
        event["content"]["channel"]["id"] = "group:123".into();
        event["sender"] = "@other:example.org".into();
        assert!(bridge(&event).is_none());
    }

    #[test]
    fn bridge_state_must_match_the_service_sender() {
        let mut state = json!({"sender":"@bridge:example.org","content":{"bridgebot":"@bridge:example.org",
            "protocol":{"id":"signal","avatar_url":"mxc://example.org/a"},"channel":{"id":"42"}}});
        assert_eq!(bridge(&state).map(|b| b.source).as_deref(), Some("Signal"));
        state["sender"] = "@other:example.org".into();
        assert!(bridge(&state).is_none());
        assert!(bridge(&json!({"name":"Signal"})).is_none());
    }
    #[test]
    fn output_is_small_square_png() -> Result<(), image::ImageError> {
        let input = image::RgbaImage::new(140, 92);
        let mut png = std::io::Cursor::new(Vec::new());
        input.write_to(&mut png, image::ImageFormat::Png)?;
        let small = square_png(png.get_ref(), 80).unwrap_or_default();
        let result = image::load_from_memory_with_format(&small, image::ImageFormat::Png)?;
        assert_eq!((result.width(), result.height()), (80, 80));
        assert!(square_png(b"unknown", 80).is_none());
        Ok(())
    }
}
