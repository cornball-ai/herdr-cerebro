// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    IO, app_home,
    avatars::{MemberPhotos, Senders},
    launch,
    speakers::Speakers,
};
use crate::{Result, auth::Desktop, read_json, save};
use matrix_sdk::{Room, RoomMemberships};
pub(crate) mod accounts;
mod caption;
mod dates;
mod member;
mod pager;
mod readers;
mod receipts;
mod topics;
use matrix_sdk::{
    config::SyncSettings,
    ruma::{events::room::message::RoomMessageEventContent, presence::PresenceState},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

const STALE: &str = "This choice is no longer current. Choose the conversation again.";
const CHANGED: &str =
    "The account, encryption or membership changed. Choose the conversation again.";
const UNAVAILABLE: &str = "Could not fetch room history. Check your connection and retry.";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Binding {
    slot: Uuid,
    room: String,
    peer: String,
    owner: String,
    #[serde(default = "Uuid::new_v4")]
    key: Uuid,
    #[serde(default)]
    draft_key: Option<Uuid>,
    #[serde(default = "encrypted_default")]
    encrypted: bool,
    // Plaintext requires a room-specific decision for this worker session.
    #[serde(skip)]
    allow_plain: bool,
    #[serde(default)]
    pub(crate) label: String,
}
impl Binding {
    fn draft_key(&self) -> Uuid {
        self.draft_key.unwrap_or(self.key)
    }

    // The Space follows a room. A draft belongs to one recipient and encryption state.
    fn refreshed(&self, mut verified: Self) -> Result<Self> {
        if self.slot != verified.slot
            || self.owner != verified.owner
            || self.room != verified.room
            || (self.encrypted && !verified.encrypted)
        {
            return Err(CHANGED);
        }
        verified.key = self.key;
        verified.draft_key = if self.peer == verified.peer && self.encrypted == verified.encrypted {
            self.draft_key
        } else {
            Some(Uuid::new_v4())
        };
        Ok(verified)
    }
}

fn encrypted_default() -> bool {
    true
}
struct Link {
    binding: Binding,
    primary: bool,
}
impl Link {
    fn refresh(&mut self, dir: &std::path::Path, verified: Binding) -> Result<()> {
        let next = self.binding.refreshed(verified)?;
        let path = if self.primary {
            dir.join("direct.json")
        } else {
            dir.join(format!("{}.binding", next.key))
        };
        save(&path, &next)?;
        self.binding = next;
        Ok(())
    }
    fn path(&self, dir: &std::path::Path) -> PathBuf {
        if self.primary {
            dir.join("space.json")
        } else {
            dir.join(format!("{}.space", self.binding.key))
        }
    }
}
pub(crate) fn safe_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(120)
        .collect()
}

fn one_peer<'a>(owner: &str, ids: &'a [String]) -> Option<&'a str> {
    if ids.len() != 2 || !ids.iter().any(|id| id == owner) {
        return None;
    }
    ids.iter()
        .find(|id| id.as_str() != owner)
        .map(String::as_str)
}

async fn participants(room: &Room) -> Result<(String, String)> {
    let people = room
        .human_member_ids(RoomMemberships::ACTIVE)
        .await
        .map_err(|_| UNAVAILABLE)?;
    // The SDK excludes service members. A private bot may be the only
    // other member. Never pick a service account out of a larger room.
    let ids = if people.len() == 1 && people[0] == room.own_user_id() {
        room.members(RoomMemberships::ACTIVE)
            .await
            .map_err(|_| UNAVAILABLE)?
            .iter()
            .map(|m| m.user_id().to_string())
            .collect::<Vec<_>>()
    } else {
        people.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    let peer_id = one_peer(room.own_user_id().as_str(), &ids).ok_or(CHANGED)?;
    let peer = matrix_sdk::ruma::UserId::parse(peer_id).map_err(|_| CHANGED)?;
    let member = room
        .get_member_no_sync(&peer)
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(CHANGED)?;
    Ok((peer.to_string(), safe_label(member.name())))
}

// Pass only explicit Matrix mentions. Never render remote HTML or infer a
// notification from an @ in a message. Bound the work for very large rooms.
fn mentions(content: &Value) -> Vec<&str> {
    let meta = &content["m.mentions"];
    let mut ids = Vec::new();
    if meta["room"] == true {
        ids.push("@room");
    }
    ids.extend(
        meta["user_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(Value::as_str)
            .filter(|id| id.len() <= 255 && matrix_sdk::ruma::UserId::parse(*id).is_ok()),
    );
    ids
}

fn row(event: &Value, owner: &str, peer: &str, speakers: &Speakers) -> Option<Value> {
    let ts = event["origin_server_ts"].as_u64()?;
    let sender = event["sender"].as_str()?;
    let mine = sender == owner;
    if !mine && !peer.is_empty() && sender != peer {
        return None;
    }
    let content = &event["content"];
    let locked = event["type"] == "m.room.encrypted";
    let text = if locked {
        "Waiting for a room key".to_owned()
    } else if event["type"] == "m.room.message" && event["unsigned"]["redacted_because"].is_null() {
        if content["m.relates_to"]["rel_type"] == "m.replace" {
            return None;
        }
        let body = if content["msgtype"] == "m.file" {
            content["body"]
                .as_str()
                .or_else(|| content["filename"].as_str())
                .unwrap_or("Attachment")
        } else {
            content["body"].as_str()?
        };
        let caption = caption::markdown(content, body);
        let body = caption.as_deref().unwrap_or(body);
        let mut clipped = body.chars().take(6000).collect::<String>();
        if clipped.len() < body.len() {
            clipped.push('…')
        }
        clipped
    } else {
        return None;
    };
    let clipped = content["body"]
        .as_str()
        .is_some_and(|s| s.chars().nth(6000).is_some());
    let relation = &content["m.relates_to"];
    let thread = relation["event_id"]
        .as_str()
        .filter(|_| !locked && relation["rel_type"] == "m.thread")
        .and_then(|id| matrix_sdk::ruma::EventId::parse(id).ok());
    let mut item = json!({"sender":sender,"text":text,"mine":mine,"time":ts,"locked":locked,"thread":thread,
        "event":event["event_id"].as_str(),"clipped":clipped,"mentions":mentions(content),
        "bot":!locked && speakers.bot(sender,owner,content)});
    if !locked && let Some(rows) = crate::captions::saved(content, sender, peer, owner) {
        item["transcript"] = rows;
        item["omitted"] = json!(content["ai.cornball.voice"]["omitted"] == true);
    }
    Some(item)
}

// Only fold an explicit tool notice, never guesses from body text. Keep
// replies, approvals, mixed blocks and messages with reactions as normal rows.
fn mark_tool(item: &mut Value, content: &Value) {
    let local = &content["ai.cornball.agent"];
    let run = &content["org.agentteams.run"];
    let Some(id) = local["tool_call_id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512)
    else {
        return;
    };
    let Some(title) = local["title"].as_str().filter(|s| !s.trim().is_empty()) else {
        return;
    };
    if item["mine"] != false
        || item["locked"] != false
        || !item["event"].is_string()
        || content["msgtype"] != "m.notice"
        || local["v"] != 1
        || local["kind"] != "tool"
        || !content["m.relates_to"].is_null()
        || !content["org.agentteams.workflow"].is_null()
        || !content["org.agentteams.coordination"].is_null()
    {
        return;
    }
    if !run.is_null() {
        let Some(blocks) = run["blocks"].as_array() else {
            return;
        };
        if run["version"] != "1"
            || run["run_id"].as_str().is_none_or(str::is_empty)
            || blocks.len() != 1
            || blocks[0]["type"] != "tool_call"
            || blocks[0]["tool_call_id"] != id
            || content["org.agentteams.progress_only"] != true
        {
            return;
        }
    } else if item["bot"] != true {
        return;
    }
    item["tool"] = true.into();
    item["title"] = title.chars().take(300).collect::<String>().into();
    item["callId"] = id.into();
    item["turn"] = json!([
        run["run_id"].as_str(),
        local["session_id"].as_str(),
        local["turn_id"].as_str()
    ])
    .to_string()
    .into();
    item["status"] = json!(cerebro_core::tool_status(&local["status"]));
}

fn joined_room(desktop: &Desktop, b: &Binding) -> Result<Room> {
    let id = matrix_sdk::ruma::RoomId::parse(&b.room).map_err(|_| CHANGED)?;
    let room = desktop.client.get_room(&id).ok_or(CHANGED)?;
    if desktop.slot != b.slot
        || room.state() != matrix_sdk::RoomState::Joined
        || room.is_space()
        || room.own_user_id().as_str() != b.owner
        || (b.encrypted && !room.encryption_state().is_encrypted())
    {
        return Err(CHANGED);
    }
    Ok(room)
}

fn room_for(desktop: &Desktop, b: &Binding) -> Result<Room> {
    let room = joined_room(desktop, b)?;
    if room.encryption_state().is_encrypted() != b.encrypted {
        return Err(CHANGED);
    }
    Ok(room)
}

// A bridge can join the owner before the other group members appear.
// Never infer a private conversation from a snapshot of its member count.
async fn bridge_group(room: &Room) -> bool {
    crate::avatars::bridge_info(room)
        .await
        .is_some_and(|info| info.group)
}

async fn check(desktop: &Desktop, b: &Binding) -> Result<Room> {
    let room = room_for(desktop, b)?;
    if b.peer == b.owner {
        let ids = room
            .human_member_ids(RoomMemberships::ACTIVE)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if ids.len() != 1 || ids[0].as_str() != b.owner {
            return Err(CHANGED);
        }
    } else if !b.peer.is_empty() && participants(&room).await?.0 != b.peer {
        return Err(CHANGED);
    }
    Ok(room)
}

const READ_ONLY: &str = "Your Matrix role does not allow posting in this room.";
const ROLE_UNKNOWN: &str = "Could not check Matrix posting permissions. Refresh to retry.";

fn post_kind(encrypted: bool, reaction: bool) -> matrix_sdk::ruma::events::MessageLikeEventType {
    use matrix_sdk::ruma::events::MessageLikeEventType as Kind;
    // Match the event sent on the wire. Like FluffyChat, check encrypted
    // messages as m.room.encrypted. The Rust SDK sends reactions in clear.
    if reaction {
        Kind::Reaction
    } else if encrypted {
        Kind::RoomEncrypted
    } else {
        Kind::RoomMessage
    }
}

async fn can_post(room: &Room, reaction: bool) -> Result<bool> {
    let encryption = room.encryption_state();
    if encryption.is_unknown() {
        return Err("Waiting for the room encryption state.");
    }
    let levels = room.power_levels().await.map_err(|_| ROLE_UNKNOWN)?;
    Ok(levels.user_can_send_message(
        room.own_user_id(),
        post_kind(encryption.is_encrypted(), reaction),
    ))
}

fn transaction(body: &Value, b: &Binding) -> Result<Uuid> {
    if !(b.encrypted || b.allow_plain) || body["key"] != b.draft_key().to_string() {
        return Err(CHANGED);
    }
    let txn = body["transaction"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or(STALE)?;
    Ok(txn)
}
fn message<'a>(body: &'a Value, b: &Binding) -> Result<(&'a str, Uuid)> {
    let txn = transaction(body, b)?;
    let text = body["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 16384)
        .ok_or("Enter a message up to 16 KiB.")?;
    Ok((text, txn))
}

fn media_type(name: &str) -> &'static str {
    match name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp3") => "audio/mpeg",
        Some("mp4") => "video/mp4",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

pub type Deferred = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send>>;

async fn send_file(
    desktop: &Desktop,
    b: &Binding,
    body: &Value,
    feed: Feed,
    window: pager::Window,
) -> Result<Deferred> {
    use matrix_sdk::{
        attachment::AttachmentConfig,
        room::reply::{EnforceThread, Reply},
        ruma::events::room::message::{AddMentions, ReplyWithinThread, TextMessageEventContent},
    };
    let txn = transaction(body, b)?;
    let text = body["text"]
        .as_str()
        .filter(|s| s.len() <= 16384)
        .ok_or(STALE)?;
    if !body["edit"].is_null() {
        return Err(STALE);
    }
    let room = check(desktop, b).await?;
    let mut config = AttachmentConfig::default().txn_id(txn.to_string().into());
    if !text.trim().is_empty() {
        config.caption = Some(TextMessageEventContent::plain(text));
    }
    if !body["thread"].is_null() || !body["reply"].is_null() {
        let page = window.verify(&room, b).await?;
        let (event_id, enforce_thread) = if body["thread"].is_null() {
            (
                page.target(&body["reply"], Action::Reply)?,
                EnforceThread::MaybeThreaded,
            )
        } else {
            let (_, target) = page.thread_target(body)?;
            let quote = if body["reply"].is_null() {
                ReplyWithinThread::No
            } else {
                ReplyWithinThread::Yes
            };
            (target, EnforceThread::Threaded(quote))
        };
        config.reply = Some(Reply {
            event_id,
            enforce_thread,
            add_mentions: AddMentions::No,
        });
    }
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = SLOT
        .try_acquire()
        .map_err(|_| "Finish the current file transfer first.")?;
    // Keep the transfer slot in the blocking job if the request times out.
    let selection = body["file"].clone();
    let (permit, file) =
        tokio::task::spawn_blocking(move || (permit, crate::files::read(&selection)))
            .await
            .map_err(|_| IO)?;
    let (name, data) = file?;
    let mime = media_type(&name).parse().map_err(|_| STALE)?;
    let room = check(desktop, b).await?;
    let key = b.room.clone();
    Ok(Box::pin(async move {
        let _permit = permit;
        let event = room
            .send_attachment(name, &mime, data, config)
            .await
            .map_err(|_| "File send unconfirmed. Check the room before retrying.")?;
        *feed
            .lock()
            .map_err(|_| IO)?
            .revisions
            .entry(key)
            .or_default() += 1;
        Ok(json!({"sent":true,"event":event.event_id}))
    }))
}

async fn send(
    desktop: &Desktop,
    b: &Binding,
    body: &Value,
    window: pager::Window,
) -> Result<Value> {
    let (text, txn) = message(body, b)?;
    let room = check(desktop, b).await?;
    if !body["edit"].is_null() {
        if !body["reply"].is_null() || !body["thread"].is_null() {
            return Err(STALE);
        }
        let page = window.verify(&room, b).await?;
        let id = page.edit_target(body)?;
        let edit = json!({"msgtype":"m.text","body":format!("* {text}"),
            "m.new_content":{"msgtype":"m.text","body":text},
            "m.relates_to":{"rel_type":"m.replace","event_id":id}});
        check(desktop, b).await?;
        let transaction: matrix_sdk::ruma::OwnedTransactionId = txn.to_string().into();
        let sent = room
            .send_raw("m.room.message", edit)
            .with_transaction_id(&transaction)
            .await
            .map_err(|_| "Edit unconfirmed. Check the room before retrying.")?;
        return Ok(
            json!({"sent":true,"event":sent.response.event_id,"encrypted":sent.encryption_info.is_some()}),
        );
    }
    let mut content = RoomMessageEventContent::text_plain(text);
    if !body["thread"].is_null() || !body["reply"].is_null() {
        window.verify(&room, b).await?.relate(&mut content, body)?;
        check(desktop, b).await?;
    }
    let event = room
        .send(content)
        .with_transaction_id(txn.to_string().into())
        .await
        .map_err(|_| "Send unconfirmed. Check the room before retrying.")?;
    Ok(
        json!({"sent":true,"event":event.response.event_id,"encrypted":event.encryption_info.is_some()}),
    )
}

enum Action {
    Reply,
    React,
}

type Reactions = std::collections::BTreeMap<String, HashMap<String, String>>;
#[derive(Default)]
struct Page {
    readers: readers::Readers,
    media: HashMap<String, crate::media::Asset>,
    items: Vec<Value>,
    reactions: HashMap<String, Reactions>,
    more: bool,
}

// A stock tooltip has no scroll area. Limit profile lookups and leave
// space for the total remaining and the action hint.
const HOVER_NAMES: usize = 16;

const EMOJI: [&str; 8] = ["👍", "❤️", "😂", "😮", "😢", "🙏", "🎉", "👎"];

fn key_allowed(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && !key.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}

impl Page {
    fn from_events(events: &[Value], b: &Binding, speakers: &Speakers) -> Self {
        let mut page = Self::default();
        let redacted = events
            .iter()
            .filter(|e| e["type"] == "m.room.redaction")
            .filter_map(|e| {
                e["content"]["redacts"]
                    .as_str()
                    .or_else(|| e["redacts"].as_str())
            })
            .collect::<std::collections::HashSet<_>>();
        let edits = crate::edits::index(events, &redacted);
        let present = events
            .iter()
            .filter_map(|e| e["event_id"].as_str())
            .chain(redacted.iter().copied())
            .collect::<std::collections::HashSet<_>>();
        let mut seen = std::collections::HashSet::new();
        let mut boundary = false;
        for e in events {
            let Some(id) = e["event_id"].as_str() else {
                continue;
            };
            if redacted.contains(id) || !e["unsigned"]["redacted_because"].is_null() {
                boundary = true;
                continue;
            }
            let rel = &e["content"]["m.relates_to"];
            if !seen.insert(id) || rel["rel_type"] == "m.replace" {
                continue;
            }
            if e["type"] == "m.reaction" && rel["rel_type"] == "m.annotation" {
                if let (Some(target), Some(key), Some(sender)) = (
                    rel["event_id"].as_str(),
                    rel["key"].as_str().filter(|k| key_allowed(k)),
                    e["sender"].as_str(),
                ) && (b.peer.is_empty() || sender == b.peer || sender == b.owner)
                {
                    page.reactions
                        .entry(target.into())
                        .or_default()
                        .entry(key.into())
                        .or_default()
                        .insert(sender.into(), id.into());
                }
            } else if let Some(mut item) = row(e, &b.owner, &b.peer, speakers) {
                if let Some(edit) = edits.get(id) {
                    let text: String = edit.text.chars().take(6000).collect();
                    let clipped = text.len() < edit.text.len();
                    item["text"] = if clipped { format!("{text}…") } else { text }.into();
                    item["clipped"] = clipped.into();
                    item["edit"] = edit.id.into();
                    item["mentions"] = mentions(edit.content).into();
                }
                // A fallback target exists for clients without threads. It
                // is not a quote. Show the topic unless the sender actually
                // replied to a specific message within the thread.
                let root = item["thread"].as_str();
                let explicit = rel["m.in_reply_to"]["event_id"]
                    .as_str()
                    .filter(|_| root.is_none() || rel["is_falling_back"] != true);
                if item["locked"] == false
                    && let Some(reply) = explicit.or(root)
                {
                    let visible = |id: &str| {
                        page.items
                            .iter()
                            .find(|p| p["event"] == id && p["locked"] == false)
                    };
                    let mut preview = visible(reply)
                        .map(topics::preview)
                        .unwrap_or_else(|| json!({"text":"Earlier message"}));
                    preview["event"] = json!(reply);
                    preview["topic"] = json!(root == Some(reply));
                    if let Some(root) = root {
                        preview["explicit"] = json!(explicit.is_some());
                        if !b.peer.is_empty() && !present.contains(root) {
                            preview["missingTopic"] = true.into();
                        } else if root != reply
                            && let Some(parent) = visible(root)
                        {
                            preview["subject"] = topics::excerpt(parent).into();
                        }
                    }
                    item["reply"] = preview;
                }
                mark_tool(&mut item, &e["content"]);
                item["editable"] = json!(
                    item["mine"] == true
                        && item["clipped"] == false
                        && item["locked"] == false
                        && e["content"]["msgtype"] == "m.text"
                        && e["content"]["formatted_body"].is_null()
                        && rel.is_null()
                        && (e["content"]["m.mentions"].is_null()
                            || e["content"]["m.mentions"] == json!({}))
                        && item["bot"] != true
                        && item["tool"] != true
                );
                if boundary {
                    item["boundary"] = true.into();
                }
                boundary = false;
                if let Some(asset) = crate::media::Asset::parse(&e["content"], &item) {
                    page.media.insert(id.to_owned(), asset);
                }
                page.items.push(item);
            } else if e["type"] == "m.room.message" {
                boundary = true;
            }
        }
        for item in &mut page.items {
            if let Some(keys) = item["event"].as_str().and_then(|id| page.reactions.get(id)) {
                if item["tool"] == true {
                    item["tool"] = false.into();
                }
                let entries = keys.iter().take(24).map(|(key, senders)| {
                    let mine = senders.contains_key(&b.owner);
                    let mut others: Vec<_> = senders.keys().filter(|id| **id != b.owner).collect();
                    others.sort_unstable();
                    others.truncate(HOVER_NAMES - usize::from(mine));
                    json!({
                        "key": key, "count": senders.len(), "mine": mine, "others": others
                    })
                });
                item["reactions"] = Value::Array(entries.collect());
            }
        }
        page
    }

    fn edit_target(&self, body: &Value) -> Result<&str> {
        self.items
            .iter()
            .find(|m| {
                m["editable"] == true
                    && m["event"] == body["edit"]
                    && m["edit"] == body["previous"]
                    && m["mine"] == true
                    && m["locked"] == false
            })
            .and_then(|m| m["event"].as_str())
            .ok_or("The original changed or is no longer available. Cancel and reopen the edit.")
    }

    // Never infer a send target from an excerpt or a stale thread view.
    // The root or a member of its thread must still be on the verified page.
    fn thread_target(
        &self,
        body: &Value,
    ) -> Result<(
        matrix_sdk::ruma::OwnedEventId,
        matrix_sdk::ruma::OwnedEventId,
    )> {
        let root = body["thread"].as_str().ok_or(STALE)?;
        let event = self
            .items
            .iter()
            .rev()
            .find(|item| {
                (item["thread"] == root || (item["thread"].is_null() && item["event"] == root))
                    && (body["reply"].is_null() || item["event"] == body["reply"])
                    && item["locked"] == false
                    && item["tool"] != true
            })
            .ok_or("This thread is no longer on the page. Open it again before sending.")?;
        let target = self.target(&event["event"], Action::Reply)?;
        Ok((
            matrix_sdk::ruma::EventId::parse(root).map_err(|_| STALE)?,
            target,
        ))
    }

    fn relate(&self, content: &mut RoomMessageEventContent, body: &Value) -> Result<()> {
        use matrix_sdk::ruma::events::{
            relation::{InReplyTo, Reply, Thread},
            room::message::Relation,
        };
        if !body["thread"].is_null() {
            let (root, id) = self.thread_target(body)?;
            content.relates_to = Some(Relation::Thread(if body["reply"].is_null() {
                Thread::plain(root, id)
            } else {
                Thread::reply(root, id)
            }));
            return Ok(());
        }
        let target = &body["reply"];
        let id = self.target(target, Action::Reply)?;
        let root = self
            .items
            .iter()
            .find(|item| item["event"] == *target)
            .and_then(|item| item["thread"].as_str());
        content.relates_to = Some(if let Some(root) = root {
            let root = matrix_sdk::ruma::EventId::parse(root).map_err(|_| STALE)?;
            Relation::Thread(Thread::reply(root, id))
        } else {
            Relation::Reply(Reply::new(InReplyTo::new(id)))
        });
        Ok(())
    }

    fn target(&self, target: &Value, action: Action) -> Result<matrix_sdk::ruma::OwnedEventId> {
        let id = target.as_str().ok_or(STALE)?;
        if !self.items.iter().any(|item| {
            item["event"] == id
                && item["locked"] == false
                && item["tool"] != true
                && (matches!(action, Action::Reply) || item["bot"] == false)
        }) {
            return Err("This message is no longer available for a reply or reaction.");
        }
        matrix_sdk::ruma::EventId::parse(id).map_err(|_| STALE)
    }
}

async fn react(
    desktop: &Desktop,
    b: &Binding,
    body: &Value,
    window: pager::Window,
) -> Result<Value> {
    use matrix_sdk::ruma::{
        EventId,
        events::{reaction::ReactionEventContent, relation::Annotation},
    };
    let txn = transaction(body, b)?;
    let key = body["emoji"]
        .as_str()
        .filter(|s| EMOJI.contains(s))
        .ok_or(STALE)?;
    let enabled = body["enabled"].as_bool().ok_or(STALE)?;
    let room = check(desktop, b).await?;
    let id = body["target"].as_str().ok_or(STALE)?;
    let page = window.for_reaction(&room, b, id).await?;
    let target = page.target(&body["target"], Action::React)?;
    let own = page
        .reactions
        .get(target.as_str())
        .and_then(|keys| keys.get(key))
        .and_then(|users| users.get(&b.owner));
    check(desktop, b).await?;
    let error = "Reaction unconfirmed. Refresh before retrying.";
    match (enabled, own) {
        (true, None) => {
            room.send(ReactionEventContent::new(Annotation::new(
                target,
                key.into(),
            )))
            .with_transaction_id(txn.to_string().into())
            .await
            .map_err(|_| error)?;
        }
        (false, Some(id)) => {
            let id = EventId::parse(id).map_err(|_| STALE)?;
            let transaction: matrix_sdk::ruma::OwnedTransactionId = txn.to_string().into();
            room.redact(&id, None, Some(transaction))
                .await
                .map_err(|_| error)?;
        }
        _ => {}
    }
    Ok(json!({"sent":true}))
}

fn sender_label(id: &str, name: &str, ambiguous: bool) -> String {
    let label = safe_label(name);
    let label = label.trim();
    if label.is_empty() || label == id {
        id.to_owned()
    } else if ambiguous || label.starts_with('@') {
        format!("{label} ({id})")
    } else {
        label.to_owned()
    }
}

// The room member profile is authoritative for display in that room. Keep
// sender untouched for grouping, edits, bot detection and copy actions.
fn visible_members(items: &[Value], group: bool) -> std::collections::BTreeSet<&str> {
    let mut ids = std::collections::BTreeSet::new();
    for item in items {
        if group
            && item["mine"] != true
            && let Some(sender) = item["sender"].as_str()
        {
            ids.insert(sender);
        }
        // A member may react without writing any messages in this page.
        for entry in item["reactions"].as_array().into_iter().flatten() {
            ids.extend(
                entry["others"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
        }
    }
    ids
}

fn sender_photos(
    items: &[Value],
    mut photos: HashMap<String, matrix_sdk::ruma::OwnedMxcUri>,
) -> Senders {
    // Prioritize recent authors. Reaction-only members still have hover
    // names but need no image, and a run of messages needs just one photo.
    items
        .iter()
        .rev()
        .filter(|item| item["mine"] != true)
        .filter_map(|item| photos.remove_entry(item["sender"].as_str()?))
        .filter(|(_, uri)| uri.is_valid())
        .collect()
}

async fn resolve_members(room: &Room, items: &mut [Value], group: bool) -> Senders {
    let mut names = HashMap::new();
    let mut photos = HashMap::new();
    for sender in visible_members(items, group) {
        let Ok(id) = matrix_sdk::ruma::UserId::parse(sender) else {
            continue;
        };
        let label = if let Ok(Some(m)) = room.get_member_no_sync(&id).await {
            if group && let Some(uri) = m.avatar_url() {
                photos.insert(sender.to_owned(), uri.to_owned());
            }
            sender_label(
                sender,
                m.display_name().unwrap_or_default(),
                m.name_ambiguous(),
            )
        } else {
            sender.to_owned()
        };
        names.insert(sender.to_owned(), label);
    }
    apply_names(items, &names, group);
    sender_photos(items, photos)
}

fn apply_names(items: &mut [Value], names: &HashMap<String, String>, group: bool) {
    for item in items {
        if let Some(entries) = item.get_mut("reactions").and_then(Value::as_array_mut) {
            for entry in entries {
                if let Some(others) = entry["others"].as_array_mut() {
                    for sender in others.iter_mut() {
                        if let Some(id) = sender.as_str()
                            && let Some(name) = names.get(id)
                        {
                            *sender = if name.eq_ignore_ascii_case("you") {
                                json!(format!("{name} ({id})"))
                            } else {
                                json!(name)
                            };
                        }
                    }
                    others.sort_unstable_by(|a, b| a.as_str().cmp(&b.as_str()));
                }
            }
        }
        if !group {
            continue;
        }
        if let Some(name) = item["sender"].as_str().and_then(|s| names.get(s)) {
            item["display"] = json!(name);
        }
        if let Some(name) = item["reply"]["sender"].as_str().and_then(|s| names.get(s)) {
            item["reply"]["display"] = json!(name);
        }
    }
}

async fn history(
    desktop: &Desktop,
    b: &Binding,
    pages: u64,
    revision: u64,
    pager: &mut pager::Pager,
    gallery: &mut crate::media::Gallery,
) -> Result<(Value, Senders, readers::Readers)> {
    let room = check(desktop, b).await?;
    let mut page = pager.read(&room, b, revision, pages).await?;
    let mode = crate::settings::previews(b.slot).unwrap_or_else(|_| "local".into());
    if mode == "off" {
        page.media.retain(|_, asset| !asset.is_link());
    }
    let mut items = page.items;
    let senders = resolve_members(&room, &mut items, b.peer.is_empty()).await;
    gallery.register(
        b.draft_key(),
        &mut items,
        page.media,
        mode == "all" || (mode == "public" && !b.encrypted && room.is_public() == Some(true)),
    );
    let details = crate::room_settings::details(&room).await;
    Ok((
        json!({"title":b.label,"details":details,"key":b.draft_key(),"peer":b.peer,"room":b.room,
        "encrypted":b.encrypted,"emoji":EMOJI,"items":items,"pages":pages,"more":page.more,"newer":pages>pager::WIDTH,"full":pages>=pager::WIDTH}),
        senders,
        page.readers,
    ))
}

// Use explicit event metadata. A normal message may mention tools, and
// a reply can contain both progress and final text.
fn progress_only(c: &Value) -> bool {
    if c.get("org.agentteams.approval").is_some() || c.get("org.agentteams.question").is_some() {
        return false;
    }
    if c["org.agentteams.progress_only"] == true || c["ai.cornball.notify"] == false {
        return true;
    }
    let mirror = &c["ai.cornball.transcript"];
    if mirror["version"] == 1 && mirror["speaker"] == "user" {
        return true;
    }
    let run = &c["org.agentteams.run"];
    if run["version"] == "1"
        && let Some(blocks) = run["blocks"].as_array()
        && !blocks.is_empty()
    {
        return blocks.iter().all(|b| match b["type"].as_str() {
            Some("tool_call" | "thinking") => true,
            Some("text") => b["isStreaming"] == true,
            _ => false,
        });
    }
    matches!(
        c["ai.cornball.agent"]["kind"].as_str(),
        Some("tool" | "thought" | "progress" | "stream" | "commentary")
    )
}

#[derive(Serialize, Deserialize)]
struct Unread {
    count: u64,
    latest: u64,
    #[serde(default, skip_serializing_if = "std::collections::VecDeque::is_empty")]
    positions: std::collections::VecDeque<receipts::Position>,
    #[serde(skip, default = "Uuid::new_v4")]
    handle: Uuid,
}

const RECENT_JOIN_MS: u64 = 48 * 60 * 60 * 1000;

fn recent_join(owner: &str, event: &Value, now: u64) -> Option<u64> {
    let at = event["origin_server_ts"].as_u64()?;
    (event["type"] == "m.room.member"
        && event["state_key"] == owner
        && event["content"]["membership"] == "join"
        && event["unsigned"]["prev_content"]["membership"] != "join"
        && now.checked_sub(at)? < RECENT_JOIN_MS)
        .then_some(at)
}

#[derive(Default)]
struct Activity {
    revisions: HashMap<String, u64>,
    topic_epochs: HashMap<String, u64>,
    reader_epochs: HashMap<String, u64>,
    outgoing: HashMap<String, receipts::Outgoing>,
    syncing_members: std::collections::HashSet<String>,
    latest: HashMap<String, u64>,
    dates_dirty: bool,
    typing: HashMap<String, std::time::Instant>,
    unread: HashMap<String, Unread>,
    counts: Option<PathBuf>,
    offline: bool,
    sync_issue: Option<&'static str>,
    retry_sync: Option<Arc<tokio::sync::Notify>>,
}
impl Activity {
    fn keys_arrived(&mut self, rooms: Option<Vec<String>>) {
        let Some(rooms) = rooms else {
            for rev in self
                .revisions
                .values_mut()
                .chain(self.topic_epochs.values_mut())
            {
                *rev += 1;
            }
            return;
        };
        for id in rooms {
            *self.revisions.entry(id.clone()).or_default() += 1;
            *self.topic_epochs.entry(id).or_default() += 1;
        }
    }
    fn restore(path: PathBuf) -> (Self, bool) {
        let mut activity = Self {
            latest: read_json(&path.with_extension("dates.json")).unwrap_or_default(),
            ..Self::default()
        };
        if path.try_exists().is_ok_and(|exists| !exists) {
            activity.counts = Some(path);
            return (activity, false);
        }
        if let Ok(counts) = read_json(&path) {
            activity.unread = counts;
            // Old readers kept the last incoming date only for unread rooms.
            for (room, row) in &activity.unread {
                if row.count > 0 && row.latest > 0 {
                    let at = activity.latest.entry(room.clone()).or_default();
                    if row.latest > *at {
                        *at = row.latest;
                        activity.dates_dirty = true;
                    }
                }
            }
            activity.counts = Some(path);
            return (activity, true);
        }
        // Never replace the original on a failed read. A broken file should
        // not prevent the other rooms from opening or trigger a backlog.
        if path.is_file()
            && !path.is_symlink()
            && std::fs::rename(
                &path,
                path.with_extension(format!("invalid-{}", Uuid::new_v4())),
            )
            .is_ok()
        {
            eprintln!("Preserved unreadable Matrix counts and started fresh.");
            activity.counts = Some(path);
        } else {
            eprintln!("Keeping Matrix unread counts in memory for this session.");
        }
        (activity, false)
    }

    fn persist(&self) -> Result<()> {
        if let Some(path) = &self.counts {
            save(path, &self.unread)?;
        }
        Ok(())
    }

    // A join can create a temporary sidebar row, never an unread message.
    fn joined(&mut self, room: &str, at: u64) {
        self.unread
            .entry(room.to_owned())
            .or_insert_with(|| Unread {
                count: 0,
                latest: at,
                positions: Default::default(),
                handle: Uuid::new_v4(),
            });
    }

    fn incoming(&mut self, room: &str, own: &str, event: &Value) -> bool {
        if let Some(id) = event["event_id"].as_str()
            && self.unread.get(room).is_some_and(|row| row.knows(id))
        {
            return false;
        }
        let message = dates::is_message(event);
        if message && let Some(stamp) = event["origin_server_ts"].as_u64() {
            self.note(room, stamp);
        }
        let incoming = message
            && !progress_only(&event["content"])
            && event["sender"].as_str().is_some_and(|id| id != own);
        if incoming {
            let u = self
                .unread
                .entry(room.to_owned())
                .or_insert_with(|| Unread {
                    count: 0,
                    latest: 0,
                    positions: Default::default(),
                    handle: Uuid::new_v4(),
                });
            u.count = u.count.saturating_add(1);
            u.latest = u
                .latest
                .max(event["origin_server_ts"].as_u64().unwrap_or_default());
        }
        let recorded = self
            .unread
            .get_mut(room)
            .is_some_and(|row| row.count > 0 && row.record(event, incoming));
        incoming || recorded
    }
    fn sync(&mut self, owner: &str, response: matrix_sdk::sync::SyncResponse) -> bool {
        let mut changed = false;
        for id in response.rooms.left.keys() {
            *self.topic_epochs.entry(id.to_string()).or_default() += 1;
            *self.revisions.entry(id.to_string()).or_default() += 1;
            self.outgoing.remove(id.as_str());
            self.reader_epochs.remove(id.as_str());
            self.dates_dirty |= self.latest.remove(id.as_str()).is_some();
            changed |= self.unread.remove(id.as_str()).is_some();
        }
        for (rid, update) in response.rooms.joined {
            // A bridge may supply member photos after the first page, in
            // room state alone. Typing and receipts still leave pages intact.
            use matrix_sdk::sync::State;
            let (State::Before(state) | State::After(state)) = &update.state;
            let mut refresh_topics = update.timeline.limited
                || state.iter().any(|e| {
                    e.get_field::<String>("type").ok().flatten().as_deref() == Some("m.room.member")
                });
            if refresh_topics || !update.timeline.events.is_empty() {
                *self.revisions.entry(rid.to_string()).or_default() += 1;
            }
            // A phone can read an event in the same sync that delivers it.
            // Establish timeline order before applying any read positions.
            let room = rid.as_str();
            for event in update.timeline.events {
                if let Ok(raw) = serde_json::from_str::<Value>(event.raw().json().get()) {
                    refresh_topics |= topics::invalidates(&raw);
                    if let Some(at) = recent_join(owner, &raw, crate::now_ms()) {
                        self.joined(room, at);
                    }
                    changed |= self.incoming(room, owner, &raw);
                } else {
                    refresh_topics = true;
                }
            }
            if refresh_topics {
                *self.topic_epochs.entry(rid.to_string()).or_default() += 1;
            }
            for event in update.ephemeral {
                if let Ok(raw) = serde_json::from_str::<Value>(event.json().get()) {
                    if raw["type"] == "m.receipt" {
                        changed |= self.receipts(room, owner, &raw["content"]);
                    } else if raw["type"] == "m.typing"
                        && let Some(ids) = raw["content"]["user_ids"].as_array()
                    {
                        if ids.iter().any(|id| id.as_str().is_some_and(|s| s != owner)) {
                            self.typing
                                .insert(room.to_owned(), std::time::Instant::now());
                        } else {
                            self.typing.remove(room);
                        }
                    }
                }
            }
            for event in update.account_data {
                if let Ok(raw) = serde_json::from_str::<Value>(event.json().get())
                    && raw["type"] == "m.fully_read"
                    && let Some(id) = raw["content"]["event_id"].as_str()
                {
                    changed |= self.read_through(room, id, None);
                }
            }
        }
        changed
    }
    fn total(&self) -> u64 {
        self.unread.values().map(|u| u.count).sum()
    }
}
type Feed = Arc<Mutex<Activity>>;
// Recover quiet rooms accepted in another client before this worker started.
// Read only our own cached membership. Never sync a member list or join a room.
async fn recently_joined(rooms: Vec<Room>, feed: Feed) {
    use matrix_sdk::ruma::events::StateEventType;
    for room in rooms {
        let owner = room.own_user_id().as_str();
        if let Ok(Some(event)) = room
            .get_state_event(StateEventType::RoomMember, owner)
            .await
            && let Ok(raw) = serde_json::to_value(event)
            && let Some(at) = recent_join(owner, &raw, crate::now_ms())
            && room.state() == matrix_sdk::RoomState::Joined
            && let Ok(mut f) = feed.lock()
        {
            f.joined(room.room_id().as_str(), at);
        }
    }
}

async fn watch(client: matrix_sdk::Client, feed: Feed) {
    let Some(owner) = client.user_id().map(ToString::to_string) else {
        return;
    };
    loop {
        let result = client
            .sync_once(
                SyncSettings::default()
                    .set_presence(PresenceState::Offline)
                    .timeout(Duration::from_secs(15)),
            )
            .await;
        let response = match result {
            Ok(response) => response,
            Err(e) => {
                let reason = crate::auth::sync_issue(&e);
                let retry = Arc::new(tokio::sync::Notify::new());
                if let Ok(mut f) = feed.lock() {
                    f.offline = true;
                    f.sync_issue = Some(reason);
                    f.retry_sync = Some(retry.clone());
                }
                let _ = tokio::time::timeout(crate::auth::retry_after(reason, 4), retry.notified())
                    .await;
                continue;
            }
        };
        let Ok(mut f) = feed.lock() else {
            return;
        };
        f.offline = false;
        f.sync_issue = None;
        f.retry_sync = None;
        if f.sync(&owner, response) && f.persist().is_err() {
            eprintln!("Unable to save local Matrix unread counts.");
        }
        f.save_dates();
    }
}
// The call bar has its own socket. It never waits behind timeline reads,
// uploads or room searches. It can only control an existing local call.
#[cfg(feature = "calls")]
#[derive(Clone)]
pub struct CallBar {
    calls: Arc<tokio::sync::Mutex<crate::calls::Calls>>,
    feed: Feed,
}

#[cfg(feature = "calls")]
impl CallBar {
    pub async fn request(&self, req: &Value) -> Result<Value> {
        let args = &req["args"];
        if args[1] != "sidebar" || args[2] != "activity" {
            return Err(STALE);
        }
        let key = args[3].as_str().ok_or(STALE)?;
        let mut calls = self.calls.lock().await;
        match args[0].as_str() {
            Some("call-bar") => {
                calls.refresh();
                Ok(json!({"call":calls.bar(key)}))
            }
            Some("call-control") => calls.control(key, self.feed.lock().map_err(|_| IO)?.offline),
            Some("call-preview") if !self.feed.lock().map_err(|_| IO)?.offline => {
                calls.preview(key)
            }
            _ => Err(STALE),
        }
    }
}

fn room_links(dir: &std::path::Path) -> Result<Vec<Link>> {
    let mut links = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|_| IO)?.flatten() {
        let p = entry.path();
        let primary = p == dir.join("direct.json");
        if !primary && p.extension().is_none_or(|e| e != "binding") {
            continue;
        }
        let Ok(mut b) = read_json::<Binding>(&p) else {
            eprintln!("Skipping an unreadable Matrix room binding.");
            continue;
        };
        if primary && b.label.is_empty() {
            b.label = "Matrix".into();
        }
        links.push(Link {
            binding: b,
            primary,
        });
    }
    Ok(links)
}

struct RoomView {
    receipt: receipts::View,
    readers: readers::Readers,
    senders: Senders,
    topics: topics::Topics,
}

pub struct Live {
    #[cfg(feature = "calls")]
    pub bar: CallBar,
    gallery: crate::media::Gallery,
    pager: pager::Pager,
    views: HashMap<Uuid, RoomView>,
    photos: MemberPhotos,
    desktop: Desktop,
    dir: PathBuf,
    links: Vec<Link>,
    choices: HashMap<Uuid, Binding>,
    invitations: HashMap<Uuid, (matrix_sdk::ruma::OwnedRoomId, String)>,
    feed: Feed,
    avatars: Arc<crate::avatars::Avatars>,
    generation: Uuid,
}
impl Live {
    pub async fn track_keys(&self) {
        let feed = self.feed.clone();
        twayblade_core::security::watch_room_keys(&self.desktop.client, move |rooms| {
            if let Ok(mut feed) = feed.lock() {
                feed.keys_arrived(rooms);
            }
        })
        .await;
    }
    // Use the local member cache immediately. A single lazy member sync can
    // refresh the visible labels without blocking reads or other rooms.
    fn warm_members(&self, room: &Room) -> Result<()> {
        let id = room.room_id().to_string();
        if room.are_members_synced()
            || !self
                .feed
                .lock()
                .map_err(|_| IO)?
                .syncing_members
                .insert(id.clone())
        {
            return Ok(());
        }
        let room = room.clone();
        let feed = self.feed.clone();
        tokio::spawn(async move {
            let done = room.sync_members().await.is_ok() && room.are_members_synced();
            if let Ok(mut f) = feed.lock() {
                f.syncing_members.remove(&id);
                if done {
                    *f.revisions.entry(id).or_default() += 1;
                }
            }
        });
        Ok(())
    }

    #[cfg(feature = "calls")]
    pub async fn in_call(&self) -> bool {
        self.bar.calls.lock().await.in_call()
    }
    pub fn refresh_previews(&mut self) {
        self.generation = Uuid::new_v4();
    }
    pub async fn verification(&mut self, body: &Value) -> Result<Value> {
        let incoming = &mut self.desktop.verification;
        if body["choice"] == "start" {
            incoming.start(&self.desktop.client, body).await?;
        } else if !body.is_null() && body["choice"].is_string() {
            incoming.respond(body).await?;
        }
        let mut status = incoming.status(&self.desktop.client);
        status["slot"] = json!(self.desktop.slot);
        status["backup"] = json!(
            self.desktop
                .client
                .encryption()
                .backups()
                .are_enabled()
                .await
        );
        Ok(status)
    }
    pub fn start(desktop: Desktop, initial: matrix_sdk::sync::SyncResponse) -> Result<Self> {
        let dir = app_home()?.join("private-room");
        let links: Vec<_> = room_links(&dir)?
            .into_iter()
            .filter(|link| link.binding.slot == desktop.slot)
            .collect();
        // The SDK resumes from its own sync token. Preserve unread messages
        // from the previous reader and accept new messages since that sync.
        // The first installation must not flag all bootstrap history.
        let path = dir.join(format!("unread-{}.json", desktop.slot));
        let (mut activity, resume) = Activity::restore(path);
        activity.sync(desktop.client.user_id().ok_or(CHANGED)?.as_str(), initial);
        if !resume {
            activity.unread.clear();
        }
        activity.retain_joined(&desktop.client);
        activity.persist()?;
        activity.save_dates();
        let feed = Arc::new(Mutex::new(activity));
        #[cfg(feature = "calls")]
        let calls = Arc::new(tokio::sync::Mutex::new(crate::calls::Calls::new(
            desktop.client.clone(),
        )));
        let unopened = desktop
            .client
            .joined_rooms()
            .into_iter()
            .filter(|room| {
                !room.is_space()
                    && !links.iter().any(|link| {
                        link.binding.slot == desktop.slot
                            && link.binding.room == room.room_id().as_str()
                    })
            })
            .collect();
        let mut bound = std::collections::HashSet::new();
        let dated_rooms = links
            .iter()
            .filter_map(|link| room_for(&desktop, &link.binding).ok())
            .filter(|room| bound.insert(room.room_id().to_owned()))
            .collect();
        tokio::spawn(dates::restore_bound_rooms(dated_rooms, feed.clone()));
        tokio::spawn(recently_joined(unopened, feed.clone()));
        tokio::spawn(receipts::restore_positions(
            desktop.client.clone(),
            feed.clone(),
        ));
        tokio::spawn(watch(desktop.client.clone(), feed.clone()));
        Ok(Self {
            #[cfg(feature = "calls")]
            bar: CallBar {
                calls,
                feed: feed.clone(),
            },
            desktop,
            dir: dir.clone(),
            links,
            gallery: crate::media::Gallery::new(&dir)?,
            pager: pager::Pager::default(),
            views: HashMap::new(),
            photos: MemberPhotos::default(),
            choices: HashMap::new(),
            invitations: HashMap::new(),
            feed,
            avatars: Arc::default(),
            generation: Uuid::new_v4(),
        })
    }
    fn matches(&self, path: &std::path::Path, space: &str, tab: &str) -> bool {
        read_json::<Value>(path).is_ok_and(|v| v["space"] == space && v["tab"] == tab)
    }

    // Local destinations and bounded avatar metadata only. Matrix IDs, media
    // URLs, message text and account credentials stay in the reader.
    fn activity(&self, feed: &Activity) -> Value {
        let mut times = std::collections::BTreeMap::new();
        let cornball_logo = self
            .dir
            .with_file_name("mods")
            .join("cerebro-views/server_cornball.png")
            .is_file();
        for link in &self.links {
            let b = &link.binding;
            let Ok(binding) = read_json::<Value>(&link.path(&self.dir)) else {
                continue;
            };
            let Some(space) = binding["space"].as_str().filter(|s| !s.contains('/')) else {
                continue;
            };
            let Ok(room) = room_for(&self.desktop, b) else {
                continue;
            };
            let time = dates::latest(&room, feed.latest.get(&b.room));
            let mut info = self.avatars.lookup(&room, &b.peer, b.key, &self.dir);
            info["server"] = json!(crate::avatars::server_badge(
                room.own_user_id(),
                cornball_logo
            ));
            info["tab"] = binding["tab"].clone();
            info["typing"] = (!feed.offline
                && feed
                    .typing
                    .get(&b.room)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(30)))
            .into();
            if let Some(unread) = feed.unread.get(&b.room).filter(|u| u.count > 0) {
                info["unread"] = json!(unread.count);
                info["handle"] = json!(unread.handle);
            }
            times.insert(
                space.to_owned(),
                json!([
                    feed.unread
                        .get(&b.room)
                        .filter(|u| u.count > 0 && u.latest > 0)
                        .map_or(time, |u| u.latest),
                    room.recency_stamp().map(u64::from).unwrap_or(0),
                    info
                ]),
            );
        }
        // The app knows which tabs still exist. Supply a second route for
        // unread rooms without a live tab. No Matrix ID in argv or shared state.
        let now = crate::now_ms();
        for (id, unread) in &feed.unread {
            if unread.count == 0
                && (now.saturating_sub(unread.latest) >= RECENT_JOIN_MS
                    || self
                        .links
                        .iter()
                        .any(|l| l.binding.slot == self.desktop.slot && l.binding.room == *id))
            {
                continue;
            }
            let Ok(rid) = matrix_sdk::ruma::RoomId::parse(id) else {
                continue;
            };
            let Some(room) = self.desktop.client.get_room(&rid) else {
                continue;
            };
            if room.state() != matrix_sdk::RoomState::Joined || room.is_space() {
                continue;
            }
            let label = room
                .name()
                .or_else(|| room.cached_display_name().map(|n| n.to_string()))
                .map(|s| safe_label(&s))
                .filter(|s| !s.is_empty() && !s.contains(['@', '!', ':', '#']))
                .unwrap_or_else(|| "Matrix".into());
            let mut info = self.avatars.lookup(&room, "", unread.handle, &self.dir);
            info["name"] = label.into();
            info["joined"] = (unread.count == 0).into();
            info["unread"] = json!(unread.count);
            info["handle"] = json!(unread.handle);
            info["server"] = json!(crate::avatars::server_badge(
                room.own_user_id(),
                cornball_logo
            ));
            times.insert(
                format!("unread-{}", unread.handle),
                json!([unread.latest, 0, info]),
            );
        }
        let invited = self.desktop.client.invited_rooms().len();
        if invited > 0 {
            times.insert(
                "unread-invites".into(),
                json!([0,0,{
                    "name":"Matrix invitations","source":"Matrix","unread":invited,
                    "handle":"invitations","invites":true
                }]),
            );
        }
        json!(times)
    }

    async fn groupme(room: &Room, label: &mut String) -> Option<(String, String)> {
        let (id, name) = crate::avatars::bridge_info(room).await?.groupme?;
        if label.trim().is_empty() && !name.trim().is_empty() {
            label.clone_from(&name);
        }
        Some((id, name))
    }

    async fn catalog(&mut self, only: Option<&str>) -> Result<Value> {
        let owner = self.desktop.client.user_id().ok_or(CHANGED)?.to_string();
        let mut options = Vec::new();
        let observed = self.feed.lock().map_err(|_| IO)?.latest.clone();
        let unread: HashMap<_, _> = self
            .feed
            .lock()
            .map_err(|_| IO)?
            .unread
            .iter()
            .map(|(id, u)| (id.clone(), u.count))
            .collect();
        // Keep one token per joined room. Concurrent pickers can reuse it
        // while the account, room and encryption state still match.
        let previous: HashMap<_, _> = self
            .choices
            .values()
            .map(|b| ((b.room.clone(), b.encrypted), b.key))
            .collect();
        let mut choices = HashMap::new();
        for room in self.desktop.client.joined_rooms() {
            let encrypted = room.encryption_state().is_encrypted();
            if only.is_some_and(|id| id != room.room_id().as_str()) || room.is_space() {
                continue;
            }
            let room_id = room.room_id().to_string();
            let mut title = room
                .name()
                .or_else(|| room.cached_display_name().map(|s| s.to_string()))
                .unwrap_or_default();
            // Build the ordinary picker from local state. Fetching membership
            // for every DM made one slow room stall discovery of all the others.
            let aliases: Vec<String> = room
                .canonical_alias()
                .into_iter()
                .chain(room.alt_aliases())
                .take(32)
                .map(|s| s.to_string())
                .collect();
            let mut search = Vec::new();
            // Local Matrix state only. A portal is a search hint, never a
            // membership check or a reason to join a room.
            let groupme = Self::groupme(&room, &mut title).await.map(|(id, name)| {
                search.push(name);
                id
            });
            let direct = room.direct_targets();
            search.extend(direct.iter().take(32).map(ToString::to_string));
            let small = (2..=3).contains(&room.active_members_count()) || !direct.is_empty();
            let mut hint = String::new();
            if small {
                let ids = room
                    .human_member_ids_no_sync(RoomMemberships::ACTIVE)
                    .await
                    .unwrap_or_default();
                let cached = ids.iter().map(ToString::to_string).collect::<Vec<_>>();
                if let Some(other) = one_peer(&owner, &cached) {
                    hint = other.to_owned();
                    if let Ok(uid) = matrix_sdk::ruma::UserId::parse(other)
                        && let Ok(Some(m)) = room.get_member_no_sync(&uid).await
                    {
                        let name = safe_label(m.name());
                        if title.is_empty() {
                            title = name.clone()
                        }
                        search.push(name);
                    }
                }
            }
            if title.is_empty() {
                title = room
                    .display_name()
                    .await
                    .map(|d| d.to_string())
                    .unwrap_or_else(|_| "Matrix room".into());
            }
            let latest = dates::latest(&room, observed.get(&room_id));
            let linked = self.links.iter().any(|l| {
                l.binding.slot == self.desktop.slot
                    && l.binding.owner == owner
                    && l.binding.room == room_id
            });
            let label = safe_label(&title);
            let key = previous
                .get(&(room_id.clone(), encrypted))
                .copied()
                .unwrap_or_else(Uuid::new_v4);
            options.push(
                json!({"key":key,"label":label,"room":room_id,"peer":hint,"encrypted":encrypted,
                "aliases":aliases,"search":search,"groupme":groupme,"latest":latest,"linked":linked,"stamp":room.recency_stamp().map(u64::from),
                "unread":unread.get(&room_id).copied().unwrap_or(0)}),
            );
            choices.insert(
                key,
                Binding {
                    slot: self.desktop.slot,
                    owner: owner.clone(),
                    room: room_id,
                    peer: String::new(),
                    allow_plain: false,
                    encrypted,
                    label,
                    draft_key: None,
                    key,
                },
            );
        }
        if let Some(room) = only {
            self.choices.retain(|_, b| b.room != room);
            self.choices.extend(choices);
        } else {
            self.choices = choices;
        }
        options.sort_by_cached_key(|v| {
            (
                std::cmp::Reverse(v["unread"].as_u64().unwrap_or(0) > 0),
                std::cmp::Reverse(v["latest"].as_u64().unwrap_or(0)),
                std::cmp::Reverse(v["stamp"].as_u64().unwrap_or(0)),
                std::cmp::Reverse(v["linked"] == true),
                v["label"].as_str().unwrap_or("").to_lowercase(),
                v["room"].as_str().unwrap_or("").to_owned(),
            )
        });
        // Membership remains under the user's control. An invite is never
        // inserted in the table of selectable, joined rooms.
        let mut invitations = Vec::new();
        if only.is_none() {
            // Each open picker may still hold its last list of invites.
            let previous: HashMap<_, _> = self
                .invitations
                .drain()
                .map(|(key, identity)| (identity, key))
                .collect();
            for room in self.desktop.client.invited_rooms() {
                let mut label = room
                    .name()
                    .map(|s| safe_label(&s))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_default();
                let (groupme, name) = Self::groupme(&room, &mut label).await.unwrap_or_default();
                if label.is_empty() {
                    label = "Invitation".to_owned();
                }
                let inviter = room
                    .invite_details()
                    .await
                    .ok()
                    .map(|i| i.inviter_id.to_string())
                    .unwrap_or_default();
                let identity = (room.room_id().to_owned(), inviter.clone());
                let key = previous
                    .get(&identity)
                    .copied()
                    .unwrap_or_else(Uuid::new_v4);
                self.invitations.insert(key, identity);
                invitations.push(
                    json!({"room":room.room_id(),"label":label,"inviter":inviter,"key":key,
                    "groupme":groupme,"search":[name]}),
                );
            }
        }
        Ok(
            json!({"choices":options,"account":owner,"slot":self.desktop.slot,
            "invitations":invitations}),
        )
    }

    async fn room_form(&self, action: &str, body: &Value) -> Result<Value> {
        if self.feed.lock().map_err(|_| IO)?.offline {
            return Err(UNAVAILABLE);
        }
        crate::create::handle(&self.desktop, action, body).await
    }

    async fn answer_invite(
        &mut self,
        key: &str,
        accept: bool,
        deferred: &mut Option<Deferred>,
    ) -> Result<Value> {
        let token = Uuid::parse_str(key).map_err(|_| STALE)?;
        let (id, inviter) = self.invitations.get(&token).ok_or(STALE)?.clone();
        let client = &self.desktop.client;
        let room = client.get_room(&id).ok_or(STALE)?;
        if room.state() != matrix_sdk::RoomState::Invited
            || Some(room.own_user_id()) != client.user_id()
            || room
                .invite_details()
                .await
                .map_err(|_| STALE)?
                .inviter_id
                .as_str()
                != inviter
            || room.state() != matrix_sdk::RoomState::Invited
        {
            return Err(STALE);
        }
        if accept {
            room.join()
                .await
                .map_err(|_| "Could not join. Refresh the invitations to check its status.")?;
        } else {
            room.leave()
                .await
                .map_err(|_| "Could not decline. Refresh the invitations to check its status.")?;
        }
        self.invitations.remove(&token);
        if accept
            && !room.is_space()
            && let Ok(matches) = self.catalog(Some(id.as_str())).await
            && let Some(key) = matches["choices"][0]["key"].as_str()
            && let Ok(opened) = self.choose(key, deferred).await
        {
            return Ok(opened);
        }
        let mut list = self.catalog(None).await?;
        list["notice"] = json!(if accept {
            "Joined. The room will appear after sync."
        } else {
            "Invitation declined."
        });
        Ok(list)
    }

    async fn choose(&mut self, key: &str, deferred: &mut Option<Deferred>) -> Result<Value> {
        let id = Uuid::parse_str(key).map_err(|_| STALE)?;
        let mut b = self.choices.get(&id).ok_or(STALE)?.clone();
        // Picker hints never grant send access. Resolve the selected
        // membership against the SDK before binding, and check on each send.
        {
            let room = room_for(&self.desktop, &b)?;
            if b.label.to_lowercase().contains("note to self")
                && room
                    .human_member_ids(RoomMemberships::ACTIVE)
                    .await
                    .is_ok_and(|ids| ids.len() == 1 && ids[0].as_str() == b.owner)
            {
                b.peer.clone_from(&b.owner);
            } else if (!room.direct_targets().is_empty()
                || (room.name().is_none() && (2..=3).contains(&room.active_members_count())))
                && !bridge_group(&room).await
                && let Ok((other, _)) = participants(&room).await
            {
                b.peer = other;
            }
        }
        self.bind(b, deferred).await
    }

    async fn bind(&mut self, b: Binding, deferred: &mut Option<Deferred>) -> Result<Value> {
        check(&self.desktop, &b).await?;
        let link = if let Some(known) = self
            .links
            .iter_mut()
            .find(|l| l.binding.slot == b.slot && l.binding.room == b.room)
        {
            known.refresh(&self.dir, b)?;
            known
        } else {
            save(&self.dir.join(format!("{}.binding", b.key)), &b)?;
            self.links.push(Link {
                binding: b,
                primary: false,
            });
            self.links.last().ok_or(IO)?
        };
        let title = &link.binding.label;
        let safe = if title.is_empty() || title.contains(['@', '!', ':', '#']) {
            "Matrix"
        } else {
            title
        };
        let dir = self.dir.clone();
        let path = link.path(&dir);
        let title = safe.to_owned();
        *deferred = Some(Box::pin(launch::select(dir, path, title)));
        Ok(Value::Null)
    }

    #[cfg(feature = "mirror")]
    async fn verify_mirror(&self, arg: &str) -> Result<Value> {
        let data: Value = serde_json::from_str(arg).map_err(|_| STALE)?;
        let owner = self.desktop.client.user_id().ok_or(CHANGED)?.to_string();
        if data["owner"] != owner {
            return Err(CHANGED);
        }
        let id = data["id"].as_str().ok_or(STALE)?;
        let room_id = data["room"].as_str().ok_or(STALE)?;
        let room = self
            .desktop
            .client
            .joined_rooms()
            .into_iter()
            .find(|r| r.room_id().as_str() == room_id && r.encryption_state().is_encrypted())
            .ok_or("Check your Matrix invitations for this session.")?;
        let create = room
            .get_state_event(matrix_sdk::ruma::events::StateEventType::RoomCreate, "")
            .await
            .map_err(|_| UNAVAILABLE)?
            .ok_or(CHANGED)?;
        let event = serde_json::to_value(create).map_err(|_| CHANGED)?;
        if !crate::mirror::matches(&event, &owner, id)? {
            return Err(CHANGED);
        }
        let (peer, _) = participants(&room).await?;
        if event["sender"] != peer {
            return Err(CHANGED);
        }

        Ok(json!({"shared":true}))
    }

    pub async fn request(&mut self, req: &Value, deferred: &mut Option<Deferred>) -> Result<Value> {
        self.gallery.expire();
        let a = &req["args"];
        let arg = |i: usize| a[i].as_str().ok_or(STALE);
        let (action, space, tab, key) = (arg(0)?, arg(1)?, arg(2)?, arg(3)?);
        #[cfg(feature = "mirror")]
        if action == "mirror-owner" {
            if self.feed.lock().map_err(|_| IO)?.offline {
                return Err(UNAVAILABLE);
            }
            return Ok(json!({"owner":self.desktop.client.user_id().ok_or(CHANGED)?}));
        }
        #[cfg(feature = "mirror")]
        if action == "mirror-verify" {
            return self.verify_mirror(key).await;
        }
        // Only pickers offer arbitrary room creation. A member card is
        // restricted to one joined sender in its bound group.
        let sidebar = space == "sidebar" && tab == "activity";
        if space == "picker" && tab == "overlay" {
            return match action {
                "room-create" | "room-search" => self.room_form(action, &req["body"]).await,
                "list" if key.is_empty() => self.catalog(None).await,
                "open" => self.choose(key, deferred).await,
                "accept" | "decline" => self.answer_invite(key, action == "accept", deferred).await,
                _ => Err(STALE),
            };
        }
        let primary = self.matches(&self.dir.join("space.json"), space, tab);
        let link = self
            .links
            .iter()
            .position(|l| self.matches(&l.path(&self.dir), space, tab));
        #[cfg(feature = "calls")]
        if sidebar && action == "open-call" {
            let room = self.bar.calls.lock().await.incoming_room(key)?;
            let list = self.catalog(Some(&room)).await?;
            let choice = list["choices"][0]["key"].as_str().ok_or(STALE)?;
            return self.choose(choice, deferred).await;
        }
        if sidebar && !matches!(action, "badge" | "open-unread") {
            return Err(STALE);
        }
        if !sidebar && !primary && link.is_none() {
            return Err("Open this conversation from the Matrix room picker.");
        }
        let media = matches!(
            action,
            "load-media"
                | "view-image"
                | "copy-image"
                | "play-animation"
                | "poll-media"
                | "stop-media"
                | "pause"
                | "seek-back"
                | "seek-forward"
                | "open-document"
                | "save-audio"
        );
        #[cfg(target_os = "linux")]
        let media = media || crate::player::seek_fraction(action).is_some();
        match action {
            "room-create" | "room-search" if primary && link.is_none() => {
                return self.room_form(action, &req["body"]).await;
            }
            "badge" => {
                let verification = self.desktop.verification.pending();
                let feed = self.feed.lock().map_err(|_| IO)?;
                return Ok(
                    json!({"unread":feed.total(),"activity":self.activity(&feed),
                    "verification":verification}),
                );
            }
            "list" => return self.catalog(None).await,
            "open-unread" => {
                let handle = Uuid::parse_str(key).map_err(|_| STALE)?;
                let id = self
                    .feed
                    .lock()
                    .map_err(|_| IO)?
                    .unread
                    .iter()
                    .find_map(|(id, u)| (u.handle == handle).then(|| id.clone()))
                    .ok_or(STALE)?;
                let list = self.catalog(Some(&id)).await?;
                let choice = list["choices"][0]["key"].as_str().ok_or(STALE)?;
                return self.choose(choice, deferred).await;
            }
            "open" => return self.choose(key, deferred).await,
            "accept" | "decline" if primary && link.is_none() => {
                return self.answer_invite(key, action == "accept", deferred).await;
            }
            "state" if link.is_none() => return self.catalog(None).await,
            "confirm-group" | "room-update" | "plain-on" | "plain-off" | "audio" | "state"
            | "send" | "react" | "member-chat" => {}
            _ if media => {}
            _ => return Err(STALE),
        }
        let index = link.ok_or(STALE)?;
        let b = &self.links[index].binding;
        if b.slot != self.desktop.slot {
            return Err("This room belongs to another account. Switch in Matrix settings.");
        }
        // Only an explicit user action can widen a DM to a group. A bridge
        // label alone never changes the recipient or the posting permission.
        if matches!(action, "state" | "confirm-group") {
            let room = joined_room(&self.desktop, b)?;
            let mut verified = b.clone();
            verified.encrypted = room.encryption_state().is_encrypted();
            let mut changed = verified.encrypted != b.encrypted;
            let mut review = false;
            if !b.peer.is_empty() && b.peer != b.owner {
                let result = check(&self.desktop, &verified).await;
                if matches!(result, Err(CHANGED))
                    && !room.encryption_state().is_unknown()
                    && crate::room_settings::joined_count(&room).await > 2
                {
                    review = true;
                } else {
                    result?;
                }
            }
            if action == "confirm-group" {
                if !review
                    || key != b.draft_key().to_string()
                    || self.feed.lock().map_err(|_| IO)?.offline
                {
                    return Err(STALE);
                }
                verified.peer.clear();
                changed = true;
            } else if review {
                return Ok(json!({"title":b.label,"room":b.room,"key":b.draft_key(),
                    "reviewGroup":true,"encrypted":verified.encrypted,"items":[],
                    "offline":self.feed.lock().map_err(|_|IO)?.offline}));
            }
            if changed {
                verified.allow_plain = false;
                check(&self.desktop, &verified).await?;
                self.links[index].refresh(&self.dir, verified)?;
                self.avatars.invalidate(self.links[index].binding.key);
            }
        }
        let b = &self.links[index].binding;
        let room = check(&self.desktop, b).await?;
        if action == "member-chat" {
            return self.member_chat(index, room, &req["body"], deferred).await;
        }
        if action == "room-update" {
            let body = &req["body"];
            if self.feed.lock().map_err(|_| IO)?.offline {
                return Err(UNAVAILABLE);
            }
            if body["key"] != b.draft_key().to_string()
                || body["room"] != b.room
                || room.encryption_state().is_unknown()
            {
                return Err(CHANGED);
            }
            crate::room_settings::update(&room, body).await?;
            self.avatars.invalidate(b.key);
            self.generation = Uuid::new_v4();
            if body["field"] == "name" {
                let mut changed = b.clone();
                changed.label = body["value"].as_str().ok_or(STALE)?.trim().to_owned();
                self.links[index].refresh(&self.dir, changed)?;
            }
            return Ok(json!({"saved":true}));
        }
        if matches!(action, "plain-on" | "plain-off") {
            if b.encrypted
                || room.encryption_state().is_unknown()
                || key != b.draft_key().to_string()
                || !can_post(&room, false).await?
            {
                return Err(CHANGED);
            }
            let binding = &mut self.links[index].binding;
            binding.allow_plain = action == "plain-on";
            binding.draft_key = Some(Uuid::new_v4());
            return Ok(json!({"ok":true}));
        }
        #[cfg(not(feature = "calls"))]
        if action == "audio" {
            return Err("Calls are unavailable in this build.");
        }
        #[cfg(feature = "calls")]
        if action == "audio" {
            let offline = self.feed.lock().map_err(|_| IO)?.offline;
            if !b.peer.is_empty() && room.active_members_count() > 2 {
                return Err(CHANGED);
            }
            let mut calls = self.bar.calls.lock().await;
            calls.refresh();
            crate::calls::check_click(&req["body"]["issued"], crate::now_ms())?;
            return calls
                .begin(room, b.draft_key(), &b.peer, &b.label, key, offline)
                .await;
        }
        if media {
            return self.gallery.request(room, b.draft_key(), action, key).await;
        }
        if action == "send" || action == "react" {
            if self.feed.lock().map_err(|_| IO)?.offline {
                return Err("Matrix is offline. Try again after reconnecting.");
            }
            if !can_post(&room, action == "react").await? {
                return Err(READ_ONLY);
            }
            let window = self
                .pager
                .fresh(b.draft_key(), req["body"]["pages"].as_u64().unwrap_or(1))?;
            if action == "send" && !req["body"]["file"].is_null() {
                *deferred = Some(
                    send_file(&self.desktop, b, &req["body"], self.feed.clone(), window).await?,
                );
                return Ok(Value::Null);
            }
            let sent = if action == "react" {
                react(&self.desktop, b, &req["body"], window).await?
            } else {
                send(&self.desktop, b, &req["body"], window).await?
            };
            *self
                .feed
                .lock()
                .map_err(|_| IO)?
                .revisions
                .entry(b.room.clone())
                .or_default() += 1;
            return Ok(sent);
        }
        let (revision, epoch, readers_epoch, offline) = {
            let mut f = self.feed.lock().map_err(|_| IO)?;
            (
                *f.revisions.entry(b.room.clone()).or_default(),
                *f.topic_epochs.entry(b.room.clone()).or_default(),
                f.reader_epochs.get(&b.room).copied().unwrap_or(0),
                f.offline,
            )
        };
        let (pages, key) = if let Some(arg) = key.strip_prefix("pages=") {
            let (depth, token) = arg.split_once(':').ok_or(STALE)?;
            let n = depth.parse::<u64>().map_err(|_| STALE)?;
            if n == 0 || n == u64::MAX {
                return Err(STALE);
            }
            (n, token)
        } else {
            (1, key)
        };
        // A worker may have expired while this tab was hidden. Never use
        // an old token for the new scope or acknowledge unseen messages.
        let resumed = self.pager.start(b.draft_key(), pages).is_ok();
        let pages = if resumed { pages } else { 1 };
        let rev = format!("{}-{}-{revision}-{pages}", self.generation, b.draft_key());
        let displayed = key.strip_prefix("seen:");
        let same = self
            .views
            .get(&b.key)
            .is_some_and(|v| v.receipt.matches(&rev, displayed.unwrap_or(key)));
        let mut result = if same {
            json!({"same":true})
        } else {
            if b.peer.is_empty() {
                self.warm_members(&room)?;
            }
            let (result, senders, mut readers) = history(
                &self.desktop,
                b,
                pages,
                revision,
                &mut self.pager,
                &mut self.gallery,
            )
            .await?;
            let receipt = receipts::View::new(rev, &result);
            let old = self.views.remove(&b.key).map(|mut view| {
                readers.inherit(&mut view.readers);
                view.topics
            });
            let topics = topics::Topics::new(&result["items"], (b.draft_key(), epoch), old);
            self.views.insert(
                b.key,
                RoomView {
                    receipt,
                    readers,
                    senders,
                    topics,
                },
            );
            result
        };
        let RoomView {
            receipt: view,
            readers,
            senders,
            topics,
        } = self.views.get_mut(&b.key).ok_or(STALE)?;
        result["topics"] = topics.snapshot(&room, b, offline);
        let mut portraits = senders.clone();
        result["readers"] = readers
            .snapshot(&room, &b.peer, readers_epoch, &mut portraits)
            .await;
        result["photos"] = self.photos.snapshot(&room, &self.dir, &portraits);
        #[cfg(feature = "calls")]
        {
            let mut calls = self.bar.calls.lock().await;
            calls.refresh();
            result["call"] = calls.panel(&room);
        }
        let permission = can_post(&room, false).await;
        let allowed = permission == Ok(true);
        result["compose"] = json!(allowed && (b.encrypted || b.allow_plain));
        result["plainChoice"] = json!(allowed && !b.encrypted);
        result["reason"] = json!(match permission {
            Ok(true) => "",
            Ok(false) => READ_ONLY,
            Err(reason) => reason,
        });
        let mut f = self.feed.lock().map_err(|_| IO)?;
        if let Some(ts) = result["items"]
            .as_array()
            .and_then(|rows| rows.iter().filter_map(|v| v["time"].as_u64()).max())
        {
            f.note(&b.room, ts);
            f.save_dates();
        }
        result["rev"] = json!(view.token);
        result["expired"] = json!(!resumed);
        result["offline"] = json!(offline);
        if same
            && revision == f.revisions.get(&b.room).copied().unwrap_or(0)
            && resumed
            && pages <= pager::WIDTH
            && let Some(shown) = displayed
            && let Some(event) = f.seen(&b.room, shown, view)?
        {
            f.queue_receipt(&self.feed, &room, event);
        }
        result["activity"] = self.activity(&f);
        result["unread"] = json!(f.total());
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typing_and_receipts_do_not_expire_the_history_window()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut activity = Activity::default();
        let mut response = matrix_sdk::sync::SyncResponse::default();
        let id = matrix_sdk::ruma::RoomId::parse("!busy:example.org")?;
        let update = response.rooms.joined.entry(id.clone()).or_default();
        update.ephemeral.push(serde_json::from_value(
            json!({"type":"m.typing","content":{"user_ids":["@other:example.org"]}}),
        )?);
        update.ephemeral.push(serde_json::from_value(
            json!({"type":"m.receipt","content":{}}),
        )?);
        let owner = "@me:example.org";
        activity.sync(owner, response.clone());
        assert!(activity.typing.contains_key(id.as_str()));
        assert!(activity.revisions.is_empty());
        response
            .rooms
            .joined
            .entry(id.clone())
            .or_default()
            .timeline
            .limited = true;
        activity.sync(owner, response);
        assert_eq!(activity.revisions.get(id.as_str()), Some(&1));
        assert_eq!(activity.topic_epochs.get(id.as_str()), Some(&1));
        Ok(())
    }

    #[test]
    fn state_only_profiles_refresh_the_room_but_do_not_count_as_messages()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use matrix_sdk::sync::{State, SyncResponse};
        let id = matrix_sdk::ruma::RoomId::parse("!group:example.org")?;
        let mut activity = Activity::default();
        for (kind, after, expected) in [
            ("m.room.topic", false, None),
            ("m.room.member", false, Some(1)),
            ("m.room.member", true, Some(2)),
        ] {
            let mut response = SyncResponse::default();
            let events = vec![serde_json::from_value(json!({"type":kind,
                "state_key":"@member:example.org","sender":"@member:example.org",
                "content":{"avatar_url":"mxc://example.org/photo","membership":"join"}}))?];
            response.rooms.joined.entry(id.clone()).or_default().state = if after {
                State::After(events)
            } else {
                State::Before(events)
            };
            activity.sync("@me:example.org", response);
            assert_eq!(activity.revisions.get(id.as_str()).copied(), expected);
            assert!(activity.unread.is_empty() && activity.latest.is_empty());
        }
        Ok(())
    }

    #[test]
    fn corrupt_metadata_does_not_disable_other_rooms() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::ensure(&root)?;
        let counts = root.join("unread.json");
        for p in [
            root.join("bad.binding"),
            root.join("direct.json"),
            counts.clone(),
        ] {
            std::fs::write(p, b"{").map_err(|_| IO)?;
        }
        save(
            &root.join("ok.binding"),
            &json!({"slot":Uuid::new_v4(),"owner":"@me:example.org",
            "room":"!valid:example.org","peer":""}),
        )?;
        let links = room_links(&root)?;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].binding.room, "!valid:example.org");
        let (activity, resume) = Activity::restore(counts.clone());
        assert!(!resume);
        activity.persist()?;
        assert!(Activity::restore(counts).1);
        assert!(
            std::fs::read_dir(&root)
                .map_err(|_| IO)?
                .flatten()
                .any(|e| e
                    .file_name()
                    .to_string_lossy()
                    .starts_with("unread.invalid-")
                    && std::fs::read(e.path()).is_ok_and(|v| v == b"{"))
        );
        std::fs::remove_dir_all(root).map_err(|_| IO)
    }
    #[test]
    fn encrypted_groups_check_the_actual_message_type()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use matrix_sdk::ruma::{
            RoomVersionId, UserId,
            events::room::power_levels::{RoomPowerLevels, RoomPowerLevelsEventContent},
        };
        let owner = UserId::parse("@member:example.org")?;
        let rules = RoomVersionId::V11.rules().ok_or("version")?;
        for (plain, encrypted, reaction) in [(50, 0, 0), (0, 50, 0), (0, 0, 50), (50, 50, 50)] {
            let content: RoomPowerLevelsEventContent = serde_json::from_value(json!({
                "events_default":plain, "events":{"m.room.encrypted":encrypted, "m.reaction":reaction}
            }))?;
            let levels = RoomPowerLevels::new(content.into(), &rules.authorization, Vec::new());
            assert_eq!(
                levels.user_can_send_message(&owner, post_kind(true, false)),
                encrypted == 0
            );
            assert_eq!(
                levels.user_can_send_message(&owner, post_kind(false, false)),
                plain == 0
            );
            assert_eq!(
                levels.user_can_send_message(&owner, post_kind(true, true)),
                reaction == 0
            );
        }
        Ok(())
    }
    #[test]
    fn own_recent_join_surfaces_a_quiet_room_without_an_unread_count() {
        let owner = "@me:example.org";
        let mut event = json!({"type":"m.room.member","origin_server_ts":500,
            "state_key":owner,"content":{"membership":"join"}});
        assert_eq!(recent_join(owner, &event, 501), Some(500));
        assert_eq!(recent_join("@other:example.org", &event, 501), None);
        assert_eq!(recent_join(owner, &event, 500 + RECENT_JOIN_MS), None);
        event["unsigned"] = json!({"prev_content":{"membership":"join"}});
        assert_eq!(recent_join(owner, &event, 501), None);
        event["content"]["membership"] = "invite".into();
        assert_eq!(recent_join(owner, &event, 501), None);
        let mut f = Activity::default();
        f.joined("!group", 500);
        assert_eq!(f.total(), 0);
        assert_eq!(f.unread["!group"].latest, 500);
        assert!(f.incoming(
            "!group",
            owner,
            &json!({"type":"m.room.message",
            "sender":"@them:example.org","origin_server_ts":800})
        ));
        f.joined("!group", 500);
        assert_eq!(f.total(), 1);
        assert_eq!(f.unread["!group"].latest, 800);
    }
    #[test]
    fn only_typed_tool_notices_without_other_content_can_fold() {
        let plain = json!({"event":"$1","mine":false,"locked":false,"bot":false,"text":"Example"});
        let mut notice = json!({"msgtype":"m.notice", "org.agentteams.progress_only":true,
            "org.agentteams.run":{"version":"1","run_id":"run","blocks":[
                {"type":"tool_call","tool_call_id":"id","arguments":{"secret":true}}]},
            "ai.cornball.agent":{"v":1,"kind":"tool","tool_call_id":"id","title":"Read","status":"succeeded"}});
        let mut item = plain.clone();
        mark_tool(&mut item, &notice);
        assert_eq!(item["status"], "completed");
        assert_eq!(item["tool"], true);
        assert!(!item.to_string().contains("secret"));
        for (key, value) in [
            ("m.relates_to", json!({"m.in_reply_to":{"event_id":"$0"}})),
            ("msgtype", json!("m.text")),
            ("org.agentteams.run", json!(null)),
            ("ai.cornball.agent", json!({"v":1,"kind":"approval"})),
        ] {
            let mut variant = notice.clone();
            variant[key] = value;
            let mut row = plain.clone();
            mark_tool(&mut row, &variant);
            assert_eq!(row, plain);
        }
        notice["org.agentteams.run"]["blocks"] =
            json!([{"type":"tool_call","tool_call_id":"id"},{"type":"text"}]);
        let mut row = plain.clone();
        mark_tool(&mut row, &notice);
        assert_eq!(row, plain);
    }
    #[test]
    fn only_a_pair_including_me() {
        let ids = ["me", "alex", "other"].map(str::to_owned);
        assert_eq!(one_peer("me", &ids[..2]), Some("alex"));
        assert!(one_peer("me", &ids).is_none());
        assert!(one_peer("me", &ids[1..]).is_none());
    }
    #[test]
    fn thread_link_uses_the_root_and_message_link_keeps_the_reply() {
        let mut event = json!({"type":"m.room.message","event_id":"$reply","origin_server_ts":1,
            "sender":"alex","content":{"body":"hi",
                "m.relates_to":{"rel_type":"m.thread","event_id":"$root"}}});
        let render = |e: &Value| row(e, "me", "", &Speakers::default()).unwrap_or_default();
        assert_eq!(render(&event)["thread"], "$root");
        assert_eq!(render(&event)["event"], "$reply");
        event["content"]["m.relates_to"]["event_id"] = json!("invalid");
        assert!(render(&event)["thread"].is_null());
        event["content"]["m.relates_to"] = json!({"rel_type":"m.reference","event_id":"$other"});
        assert!(render(&event)["thread"].is_null());
    }

    #[test]
    fn thread_topics_and_explicit_replies_keep_their_own_targets() -> Result<()> {
        let b = mock();
        let event = |id: &str, text: &str, rel: Value| {
            json!({
                "event_id":id,"type":"m.room.message","origin_server_ts":1,
                "sender":b.peer,"content":{"msgtype":"m.text","body":text,"m.relates_to":rel}
            })
        };
        let root = event("$topic", "Original question", Value::Null);
        let other = event("$other", "Separate discussion", Value::Null);
        let mut rel = json!({"rel_type":"m.thread","event_id":"$topic","is_falling_back":true});
        let follow = event("$follow", "And then?", rel.clone());
        rel["m.in_reply_to"] = json!({"event_id":"$follow"});
        let fallback = event("$fallback", "Update", rel.clone());
        rel["is_falling_back"] = json!(false);
        let quote = event("$quote", "Answer", rel.clone());
        rel["m.in_reply_to"] = json!({"event_id":"$topic"});
        let direct = event("$direct", "Reply to root", rel);
        let page = Page::from_events(
            &[root, other, follow.clone(), fallback, quote, direct],
            &b,
            &Speakers::default(),
        );
        for item in &page.items[2..4] {
            assert_eq!(item["reply"]["explicit"], false);
            assert_eq!(item["reply"]["text"], "Original question");
            assert_eq!(item["reply"]["topic"], true);
        }
        assert_eq!(page.items[4]["reply"]["text"], "And then?");
        assert_eq!(page.items[4]["reply"]["topic"], false);
        assert_eq!(page.items[4]["reply"]["subject"], "Original question");
        assert_eq!(page.items[5]["reply"]["topic"], true);
        assert_eq!(page.items[5]["reply"]["explicit"], true);
        assert_eq!(page.items[5]["reply"]["text"], "Original question");
        let redaction = json!({"type":"m.room.redaction","redacts":"$topic"});
        let hidden = Page::from_events(&[redaction, follow.clone()], &b, &Speakers::default());
        assert!(hidden.items[0]["reply"]["missingTopic"].is_null());
        let short = Page::from_events(&[follow], &b, &Speakers::default());
        assert_eq!(short.items[0]["reply"]["event"], "$topic");
        assert_eq!(short.items[0]["reply"]["missingTopic"], true);
        let mut text = RoomMessageEventContent::text_plain("Response");
        page.relate(&mut text, &json!({"reply":"$follow"}))?;
        let r = &json!(text)["m.relates_to"];
        assert_eq!(r["rel_type"], "m.thread");
        assert_eq!(r["event_id"], "$topic");
        assert_eq!(r["m.in_reply_to"]["event_id"], "$follow");
        assert_ne!(r["is_falling_back"], true);
        page.relate(&mut text, &json!({"reply":"$other"}))?;
        assert!(json!(text)["m.relates_to"]["rel_type"].is_null());
        assert!(page.relate(&mut text, &json!({"reply":"$absent"})).is_err());
        for (reply, expected) in [
            (None, "$direct"),
            (Some("$topic"), "$topic"),
            (Some("$quote"), "$quote"),
        ] {
            page.relate(&mut text, &json!({"thread":"$topic","reply":reply}))?;
            let event = json!(text);
            let relation = &event["m.relates_to"];
            assert_eq!(relation["event_id"], "$topic");
            assert_eq!(relation["rel_type"], "m.thread");
            assert_eq!(relation["m.in_reply_to"]["event_id"], expected);
            assert_eq!(relation["is_falling_back"] == true, reply.is_none());
        }
        for bad in [
            json!({"thread":"$absent"}),
            json!({"thread":"$topic","reply":"$other"}),
            json!({"thread":"$follow"}),
            json!({"thread":42}),
        ] {
            assert!(page.relate(&mut text, &bad).is_err());
        }
        let mut page = page;
        page.items[5]["tool"] = true.into();
        let (_, last) = page.thread_target(&json!({"thread":"$topic"}))?;
        assert_eq!(last.as_str(), "$quote");
        assert!(
            page.thread_target(&json!({"thread":"$topic","reply":"$direct"}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn only_message_text_is_rendered() {
        let mut e = json!({"type":"m.room.message","origin_server_ts":1,"sender":"alex",
            "content":{"body":"hello","formatted_body":"<img src='secret'>"}});
        let speakers = Speakers::default();
        let rendered = row(&e, "me", "alex", &speakers);
        assert_eq!(
            rendered.as_ref().and_then(|v| v["text"].as_str()),
            Some("hello")
        );
        assert!(!json!(rendered).to_string().contains("secret"));
        e["sender"] = json!("other");
        assert!(row(&e, "me", "alex", &speakers).is_none());
        e["sender"] = json!("me");
        e["type"] = json!("m.room.encrypted");
        assert_eq!(
            row(&e, "me", "alex", &speakers).map(|v| v["locked"].clone()),
            Some(json!(true))
        );
    }
    pub(super) fn mock() -> Binding {
        Binding {
            key: Uuid::new_v4(),
            draft_key: None,
            slot: Uuid::new_v4(),
            room: "!test:example.invalid".into(),
            peer: "@a:example.invalid".into(),
            owner: "@b:example.invalid".into(),
            encrypted: true,
            allow_plain: false,
            label: "A".into(),
        }
    }
    #[test]
    fn bot_mp3_without_filename_keeps_one_playable_handle_on_refresh() -> Result<()> {
        let mut binding = mock();
        binding.peer.clear();
        let event = json!({"type":"m.room.message","event_id":"$episode",
            "sender":"@radio:example.org","origin_server_ts":1,
            "content":{"msgtype":"m.audio","url":"mxc://example.org/episode",
            "body":"Episode.mp3","info":{"mimetype":"audio/mpeg","size":4701502,"duration":3281000}}});
        let mut gallery = crate::media::Gallery::default();
        let mut first = None;
        for _ in 0..2 {
            let mut page =
                Page::from_events(std::slice::from_ref(&event), &binding, &Speakers::default());
            gallery.register(binding.draft_key(), &mut page.items, page.media, false);
            let asset = &page.items[0]["asset"];
            assert_eq!(asset["kind"], "audio");
            assert_eq!(asset["name"], "Episode.mp3");
            assert_eq!(asset["bytes"], 4701502);
            assert_eq!(asset["audio"]["duration"], 3281.0);
            assert_eq!(asset["auto"], false);
            assert!(!asset.to_string().contains("mxc://"));
            let id = asset["id"].as_str().ok_or(STALE)?;
            assert_eq!(first.get_or_insert_with(|| id.to_owned()), id);
        }
        Ok(())
    }

    #[test]
    fn own_pdf_stays_visible_in_note_to_self() {
        let mut binding = mock();
        binding.peer = binding.owner.clone();
        let event = json!({"type":"m.room.message","event_id":"$f","sender":binding.owner,
            "origin_server_ts":1,"content":{"msgtype":"m.file","url":"mxc://example.org/file",
                "body":"Invoice.pdf","info":{"mimetype":"application/pdf",
                "thumbnail_url":"mxc://example.org/thumbnail","size":1234}}});
        let mut page = Page::from_events(&[event], &binding, &Speakers::default());
        let mut gallery = crate::media::Gallery::default();
        gallery.register(binding.draft_key(), &mut page.items, page.media, true);
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item["mine"], true);
        assert_eq!(item["asset"]["name"], "Invoice.pdf");
        assert_eq!(item["asset"]["kind"], "file");
        assert_eq!(item["asset"]["auto"], false);
    }

    #[test]
    fn display_names_are_local_labels_not_identities() {
        let user = "@bridge42:example.org";
        assert_eq!(sender_label(user, "  Sam\u{202e}\n", false), "Sam");
        assert_eq!(
            sender_label(user, "Sam", true),
            "Sam (@bridge42:example.org)"
        );
        assert_eq!(sender_label(user, " ", false), user);
        assert_eq!(
            sender_label(user, "@other:example.org", false),
            "@other:example.org (@bridge42:example.org)"
        );
    }

    #[test]
    fn reopening_preserves_the_space_but_invalidates_stale_drafts() -> Result<()> {
        let b = mock();
        let packet = json!({"transaction":Uuid::new_v4(),"key":b.key,"text":"hello"});
        let mut renamed = b.clone();
        renamed.label = "Changed label".into();
        assert_eq!(b.refreshed(renamed)?.draft_key(), b.draft_key());
        let mut chosen = b.clone();
        chosen.key = Uuid::new_v4();
        assert!(message(&packet, &b.refreshed(chosen.clone())?).is_ok());
        chosen.peer.clear();
        let group = b.refreshed(chosen.clone())?;
        assert_eq!(group.key, b.key);
        assert!(message(&packet, &group).is_err());
        chosen.peer = "@new:example.invalid".into();
        let dm = group.refreshed(chosen.clone())?;
        assert_eq!(dm.key, b.key);
        assert!(message(&packet, &dm).is_err());
        let fresh = json!({"transaction":Uuid::new_v4(),"key":dm.draft_key(),"text":"new"});
        assert!(message(&fresh, &dm).is_ok());
        chosen.encrypted = false;
        assert!(dm.refreshed(chosen.clone()).is_err());
        assert_ne!(
            chosen.refreshed(dm.clone())?.draft_key(),
            chosen.draft_key()
        );
        chosen.room = "!other:example.invalid".into();
        assert!(chosen.refreshed(dm).is_err());
        Ok(())
    }
    #[test]
    fn regression_group_sends_use_the_current_room_key() {
        let mut group = mock();
        group.peer.clear();
        let draft = json!({"transaction":Uuid::new_v4(),"key":group.key,"text":"Group post"});
        assert!(message(&draft, &group).is_ok());
        group.draft_key = Some(Uuid::new_v4());
        assert!(message(&draft, &group).is_err());
    }

    #[test]
    fn plaintext_consent_is_limited_to_one_worker() -> Result<()> {
        let mut b = mock();
        b.encrypted = false;
        b.allow_plain = true;
        let packet = json!({"transaction":Uuid::new_v4(),"key":b.key,"text":"hello"});
        assert!(message(&packet, &b).is_ok());
        let restored: Binding =
            serde_json::from_value(serde_json::to_value(&b).map_err(|_| IO)?).map_err(|_| IO)?;
        assert!(message(&packet, &restored).is_err());
        Ok(())
    }
    #[test]
    fn only_a_current_encrypted_binding_can_send() {
        let mut b = mock();
        let mut packet = json!({"transaction":Uuid::new_v4(),"key":b.key,"text":"hello"});
        assert!(message(&packet, &b).is_ok());
        assert!(message(&packet, &mock()).is_err());
        b.encrypted = false;
        assert!(message(&packet, &b).is_err());
        b.encrypted = true;
        packet["text"] = json!(" \n");
        assert!(message(&packet, &b).is_err());
    }
    #[test]
    fn message_activity_ignores_reads_edits_reactions_and_older_history() {
        let mut feed = Activity::default();
        let mut msg = json!({"type":"m.room.message","sender":"me","origin_server_ts":1234});
        assert!(!feed.incoming("room", "me", &msg));
        assert_eq!(feed.latest["room"], 1234);
        feed.note("room", 12);
        msg["origin_server_ts"] = json!(1345);
        msg["content"] = json!({"m.relates_to":{"rel_type":"m.replace"}});
        feed.incoming("room", "me", &msg);
        for kind in ["m.reaction", "m.receipt", "m.room.member"] {
            feed.incoming(
                "room",
                "me",
                &json!({"type":kind,"sender":"peer","origin_server_ts":1456}),
            );
        }
        assert_eq!(feed.latest["room"], 1234);
        assert!(feed.incoming(
            "room",
            "me",
            &json!({"type":"m.room.encrypted","sender":"peer","origin_server_ts":1456})
        ));
        assert_eq!(feed.latest["room"], 1456);
        assert_eq!(feed.total(), 1);
    }
    #[test]
    fn unread_groups_finals_and_humans_without_tool_or_typing_noise() {
        let mut feed = Activity::default();
        let mut accept = |content: Value| {
            feed.incoming(
                "r",
                "me",
                &json!({"type":"m.room.message","sender":"other","content":content}),
            )
        };
        for c in [
            json!({"ai.cornball.agent":{"kind":"tool"}}),
            json!({"ai.cornball.agent":{"kind":"thought"}}),
            json!({"org.agentteams.progress_only":true}),
            json!({"ai.cornball.transcript":{"version":1,"speaker":"user"}}),
            json!({"org.agentteams.run":{"version":"1","blocks":[{"type":"text","isStreaming":true},{"type":"tool_call"}]}}),
        ] {
            assert!(!accept(c));
        }
        assert!(accept(json!({"body":"tool_call"})));
        assert!(accept(
            json!({"ai.cornball.transcript":{"version":1,"speaker":"assistant"}})
        ));
        assert!(accept(
            json!({"org.agentteams.run":{"version":"1","blocks":[{"type":"thinking"},{"type":"text"}]}})
        ));
        assert_eq!(feed.total(), 3);
        assert_eq!(feed.unread.len(), 1);
    }

    #[test]
    fn unread_checkpoint_survives_restart_but_a_stale_view_cannot_clear_it() -> Result<()> {
        let mut feed = Activity::default();
        feed.incoming(
            "r",
            "me",
            &json!({"type":"m.room.message","sender":"bot",
            "origin_server_ts":12, "content":{"body":"private text"}}),
        );
        let encoded = serde_json::to_string(&feed.unread).map_err(|_| IO)?;
        assert!(!encoded.contains("private text"));
        let handle = feed.unread["r"].handle;
        feed.unread = serde_json::from_str(&encoded).map_err(|_| IO)?;
        assert_ne!(feed.unread["r"].handle, handle);
        assert_eq!(feed.unread["r"].latest, 12);
        let view = receipts::View::new("after".into(), &json!({"items":[{"event":"$last"}]}));
        assert!(feed.seen("r", "before", &view)?.is_none());
        assert_eq!(feed.total(), 1);
        assert!(feed.seen("r", &view.token, &view)?.is_some());
        assert_eq!(feed.total(), 0);
        Ok(())
    }

    #[test]
    fn unread_counts_only_incoming_messages() {
        let mut f = Activity::default();
        for (sender, event) in [
            ("me", "m.room.message"),
            ("alex", "m.reaction"),
            ("alex", "m.room.message"),
        ] {
            f.incoming("room", "me", &json!({"sender":sender,"type":event}));
        }
        assert_eq!(f.total(), 1);
    }

    #[test]
    fn group_photos_follow_authors_including_bridged_members() {
        use matrix_sdk::ruma::OwnedMxcUri;
        let wa = "@whatsapp_1:example.org";
        let gm = "@groupme_2:example.org";
        let rows = [
            json!({"sender":wa}),
            json!({"sender":gm}),
            json!({"sender":gm}),
            json!({"sender":"self","mine":true}),
            json!({"sender":"outside"}),
        ];
        let photos = [wa, gm, "self", "reactor", "outside"]
            .into_iter()
            .map(|id| {
                (
                    id.to_owned(),
                    OwnedMxcUri::from(if id == "outside" {
                        "https://example.org/image"
                    } else {
                        "mxc://example.org/image"
                    }),
                )
            })
            .collect();
        let authors = sender_photos(&rows, photos);
        assert_eq!(
            authors.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
            [gm, wa]
        );
    }

    #[test]
    fn hover_names_include_reactors_without_messages_and_keep_the_owner_separate() {
        let mut b = mock();
        b.peer.clear();
        let reaction = |event: &str, user: &str, key: &str| {
            json!({
                "type":"m.reaction","sender":user,"event_id":event,
                "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$one","key":key}}
            })
        };
        let events = [
            json!({"type":"m.room.message","event_id":"$one","sender":b.owner,
                   "origin_server_ts":1,"content":{"body":"Hello"}}),
            reaction("$a", "@z:example.org", "🦀"),
            reaction("$b", "@z:example.org", "🦀"),
            reaction("$c", "@a:example.org", "🦀"),
            reaction("$d", &b.owner, "🦀"),
            reaction("$e", "@unknown:example.org", "👍"),
            reaction("$f", "@gone:example.org", "👍"),
            json!({"type":"m.room.redaction","redacts":"$f"}),
        ];
        let mut page = Page::from_events(&events, &b, &Speakers::default());
        assert_eq!(
            visible_members(&page.items, true)
                .into_iter()
                .collect::<Vec<_>>(),
            ["@a:example.org", "@unknown:example.org", "@z:example.org"]
        );
        apply_names(
            &mut page.items,
            &HashMap::from([
                ("@z:example.org".into(), "Alex".into()),
                ("@a:example.org".into(), "You".into()),
            ]),
            true,
        );
        assert_eq!(
            page.items[0]["reactions"],
            json!([
                {"key":"👍","count":1,"mine":false,"others":["@unknown:example.org"]},
                {"key":"🦀","count":3,"mine":true,"others":["Alex","You (@a:example.org)"]}
            ])
        );
    }

    #[test]
    fn large_reaction_preserves_count_and_reserves_space_for_owner() {
        let mut b = mock();
        b.peer.clear();
        let mut events = vec![
            json!({"type":"m.room.message","event_id":"$one","sender":b.owner,
            "origin_server_ts":1,"content":{"body":"Hello"}}),
        ];
        for i in 0..30 {
            let sender = if i == 0 {
                b.owner.clone()
            } else {
                format!("@person{i}:example.org")
            };
            events.push(json!({"type":"m.reaction","sender":sender,"event_id":format!("$r{i}"),
                "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$one","key":"👍"}}}));
        }
        let page = Page::from_events(&events, &b, &Speakers::default());
        let entry = &page.items[0]["reactions"][0];
        assert_eq!(entry["mine"], true);
        assert_eq!(entry["count"], 30);
        assert_eq!(visible_members(&page.items, true).len(), HOVER_NAMES - 1);
    }

    #[test]
    fn bot_replies_and_human_reactions_validate_visible_targets() -> Result<()> {
        let b = mock();
        let item = json!({"type":"m.room.message","event_id":"$one","sender":b.peer,"origin_server_ts":1,"content":{"body":"Hello"}});
        let reply = json!({"type":"m.room.message","event_id":"$two","sender":b.owner,"origin_server_ts":2,
            "content":{"body":"Hi","m.relates_to":{"m.in_reply_to":{"event_id":"$one"}}}});
        let react = |id: &str, sender: &str| {
            json!({"type":"m.reaction","sender":sender,"event_id":id,
            "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$one","key":"👍"}}})
        };
        let events = [
            item,
            reply,
            react("$a", &b.owner),
            react("$b", &b.peer),
            react("$c", &b.peer),
            react("$d", "@other:example.org"),
            json!({"type":"m.room.redaction","content":{"redacts":"$a"}}),
        ];
        let mut page = Page::from_events(&events, &b, &Speakers::default());
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[1]["reply"]["text"], "Hello");
        assert_eq!(
            page.items[0]["reactions"],
            json!([{"key":"👍","count":1,"mine":false,"others":[b.peer]}])
        );
        assert_eq!(
            visible_members(&page.items, false)
                .into_iter()
                .collect::<Vec<_>>(),
            [b.peer.as_str()]
        );
        apply_names(
            &mut page.items,
            &HashMap::from([(b.peer.clone(), "Alex".into())]),
            false,
        );
        assert_eq!(page.items[0]["reactions"][0]["others"], json!(["Alex"]));
        assert!(page.items[0]["display"].is_null());
        assert!(page.items[1]["reply"]["display"].is_null());
        assert_eq!(page.target(&json!("$one"), Action::React)?.as_str(), "$one");
        assert!(page.target(&json!("$unknown"), Action::React).is_err());
        for flag in ["bot", "locked", "tool"] {
            page.items[0][flag] = json!(true);
            assert!(page.target(&json!("$one"), Action::React).is_err());
            assert_eq!(
                page.target(&json!("$one"), Action::Reply).is_ok(),
                flag == "bot"
            );
            page.items[0][flag] = json!(false);
        }
        Ok(())
    }

    #[test]
    fn only_explicit_mentions_reach_chat() {
        let content = json!({"body":"@other", "m.mentions":{"room":true,
            "user_ids":["@demo:example.org", "bad", 1]}});
        assert_eq!(mentions(&content), ["@room", "@demo:example.org"]);
        assert!(mentions(&json!({"body":"@room"})).is_empty());
    }

    #[test]
    fn edits_preserve_original_identity_and_resolve_before_reply_previews() -> Result<()> {
        let b = mock();
        let original = json!({"type":"m.room.message","event_id":"$o","sender":b.owner,
            "origin_server_ts":1,"content":{"msgtype":"m.text","body":"First","m.mentions":{}}});
        let replacement = |id: &str, sender: &str, at: u64, body: &str| {
            json!({
            "type":"m.room.message","event_id":id,"sender":sender,"origin_server_ts":at,
            "content":{"body":"* fallback","msgtype":"m.text",
              "m.new_content":{"msgtype":"m.text","body":body,"m.mentions":{"room":true}},
              "m.relates_to":{"rel_type":"m.replace","event_id":"$o"}}})
        };
        let mut events = vec![
            original.clone(),
            original,
            json!({"type":"m.room.message","event_id":"$reply","sender":b.peer,"origin_server_ts":2,
            "content":{"body":"Yes","m.relates_to":{"m.in_reply_to":{"event_id":"$o"}}}}),
        ];
        events.extend((0..85).map(|_| json!({"type":"m.room.member"})));
        events.extend([
            replacement("$3", &b.owner, 3, "Three"),
            replacement("$2", &b.owner, 2, "Two"),
            replacement("$4", &b.peer, 4, "Other"),
        ]);
        let mut wrong = replacement("$5", &b.owner, 5, "Other room");
        wrong["room_id"] = json!("!other:example.org");
        events.push(wrong);
        let mut malformed = replacement("$6", &b.owner, 6, "Bad");
        malformed["content"]["m.new_content"]["msgtype"] = json!("m.file");
        events.push(malformed);
        let render = |e: &[Value]| Page::from_events(e, &b, &Speakers::default());
        let page = render(&events);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0]["text"], "Three");
        assert_eq!(page.items[0]["mentions"], json!(["@room"]));
        assert_eq!(page.items[0]["time"], 1);
        assert_eq!(page.items[1]["reply"]["text"], "Three");
        assert_eq!(
            page.edit_target(&json!({"edit":"$o","previous":"$3"}))?,
            "$o"
        );
        assert!(
            page.edit_target(&json!({"edit":"$o","previous":"$2"}))
                .is_err()
        );
        assert!(page.edit_target(&json!({"edit":"$reply"})).is_err());
        for (event, want) in [("$3", "Two"), ("$2", "First")] {
            events.push(json!({"type":"m.room.redaction","redacts":event}));
            assert_eq!(render(&events).items[0]["text"], want);
        }
        events.push(json!({"type":"m.room.redaction","redacts":"$o"}));
        assert_eq!(render(&events).items.len(), 1);
        Ok(())
    }
}
