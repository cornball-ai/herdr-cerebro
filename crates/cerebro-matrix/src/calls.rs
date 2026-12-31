// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One MatrixRTC call per desktop. Only the persistent top bar renews its
//! lease. The worker owns the SDK session, capture, encryption and signalling.
pub(crate) mod captions;
mod speaker;
use crate::{Result, call_video::Preview};
use matrix_sdk::{Client, Room, RoomState};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, Instant, timeout},
};
use twayblade_core::calls::{
    CallActivity, CallClient, CallError, CallHandle, CallPhase, EndReason, IncomingAction,
    IncomingCall, NativeControl, Participant, ringing::now_ms,
};
use uuid::Uuid;

const STALE: &str = "This call has changed. Check the room and try again.";
const BUSY: &str = "Hang up the current call first.";
const OFFLINE: &str = "Matrix is offline. Reconnect before starting a call.";
const LOST: &str = "Call controls disconnected. The call has ended.";
const LEASE: Duration = Duration::from_secs(12);
// The Linux capture path can publish raw frames through WebRTC's VP8
// encoder. The optional NVENC feature adds hardware encoding.
const CAMERA: bool = cfg!(all(target_os = "linux", target_arch = "x86_64"));

// A queued click must not ring a room after the UI has timed out.
pub fn check_click(issued: &Value, now: u64) -> Result<()> {
    match issued.as_u64().and_then(|then| now.checked_sub(then)) {
        Some(0..=10_000) => Ok(()),
        _ => Err(STALE),
    }
}

fn failure(error: CallError) -> &'static str {
    match error {
        CallError::NoFoci | CallError::UnsupportedServer => {
            "No trusted LiveKit service for this room. Check Matrix call discovery."
        }
        CallError::PermissionDenied | CallError::PermissionRestricted if CAMERA => {
            "Check microphone and camera permissions in desktop settings."
        }
        CallError::PermissionDenied | CallError::PermissionRestricted => {
            "Allow microphone access in desktop settings."
        }
        CallError::DeviceUnavailable if CAMERA => "Check your camera, microphone and audio output.",
        CallError::DeviceUnavailable => "Check the default microphone and audio output.",
        CallError::MembershipForbidden => "The room does not allow you to join calls.",
        CallError::AlreadyActive => BUSY,
        CallError::MediaE2eeRequired | CallError::UnencryptedRoom | CallError::KeyRejected => {
            "Could not establish encrypted media."
        }
        CallError::InvalidRoom | CallError::StaleRequest => STALE,
        CallError::ReconnectTimeout => "The call could not reconnect.",
        _ => "Could not connect audio. Check Matrix and LiveKit.",
    }
}

fn finished(reason: EndReason) -> &'static str {
    match reason {
        EndReason::Declined => "Call declined.",
        EndReason::RingExpired => "No answer.",
        EndReason::Failed => "Call disconnected.",
        _ => "Call ended.",
    }
}

fn command(arg: &str) -> Result<(&str, Uuid)> {
    let (name, id) = arg.split_once(':').ok_or(STALE)?;
    Ok((name, Uuid::parse_str(id).map_err(|_| STALE)?))
}

struct Active {
    captions: Option<captions::Captions>,
    id: Uuid,
    preview: watch::Receiver<Option<Preview>>,
    room: Room,
    label: String,
    state: watch::Receiver<Value>,
    control: mpsc::Sender<Control>,
    pulse: watch::Sender<Instant>,
}

impl Active {
    fn snapshot(&self) -> Value {
        let mut state = self.state.borrow().clone();
        state["label"] = json!(self.label);
        state["id"] = json!(self.id);
        state
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Control {
    Muted(bool),
    Camera(bool),
    End,
}

fn camera_control(op: &str, state: &Value, offline: bool, now: u64) -> Result<Control> {
    if !CAMERA {
        return Err(STALE);
    }
    if op == "camera-off" {
        return Ok(Control::Camera(false));
    }
    let issued = op
        .strip_prefix("camera-on-")
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or(STALE)?;
    check_click(&json!(issued), now)?;
    if offline {
        return Err(OFFLINE);
    }
    if state["phase"] != "connected"
        || state["camera"] != false
        || state["peers"].as_u64().unwrap_or_default() == 0
    {
        return Err(STALE);
    }
    Ok(Control::Camera(true))
}

pub struct Calls {
    sdk: CallClient,
    client: Client,
    _observer: mpsc::Sender<IncomingAction>,
    updates: watch::Receiver<CallActivity>,
    // Only local opaque references cross the panel interface.
    invites: HashMap<String, Uuid>,
    active: Option<Active>,
}

impl Calls {
    pub fn new(client: Client) -> Self {
        let sdk = CallClient::new(client.clone());
        let (observer, updates) = sdk.watch_calls();
        Self {
            sdk,
            client,
            _observer: observer,
            updates,
            invites: HashMap::new(),
            active: None,
        }
    }

    pub fn in_call(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.state.borrow()["phase"] != "ended")
    }

    pub fn refresh(&mut self) {
        let now = now_ms();
        let updates = self.updates.borrow();
        self.invites.retain(|event, _| {
            updates
                .incoming_calls
                .iter()
                .any(|call| call.event_id == *event && call.expires > now)
        });
        for call in &updates.incoming_calls {
            if call.expires > now
                && self.client.joined_rooms().iter().any(|room| {
                    room.room_id().as_str() == call.room_id
                        && room.encryption_state().is_encrypted()
                })
            {
                self.invites
                    .entry(call.event_id.clone())
                    .or_insert_with(Uuid::new_v4);
            }
        }
    }

    fn invitation(&self, id: Uuid) -> Result<IncomingCall> {
        self.updates
            .borrow()
            .incoming_calls
            .iter()
            .find(|c| self.invites.get(&c.event_id) == Some(&id) && c.expires > now_ms())
            .cloned()
            .ok_or(STALE)
    }

    pub fn incoming_room(&self, key: &str) -> Result<String> {
        Ok(self
            .invitation(Uuid::parse_str(key).map_err(|_| STALE)?)?
            .room_id)
    }

    pub fn panel(&self, room: &Room) -> Value {
        if !room.encryption_state().is_encrypted() {
            return Value::Null;
        }
        let id = room.room_id().as_str();
        if let Some(active) = &self.active
            && active.state.borrow()["phase"] != "ended"
        {
            if id != active.room.room_id().as_str() {
                return json!({"phase":"busy"});
            }
            let preview = active.preview.borrow().as_ref().map(|p| p.key());
            let (sequence, captions) = active
                .captions
                .as_ref()
                .and_then(captions::Captions::rows)
                .unwrap_or_default();
            return json!({"phase":"here","preview":preview,"captions":captions,"sequence":sequence,"session":active.id});
        }
        let updates = self.updates.borrow();
        if let Some(call) = updates.incoming_calls.iter().find(|c| c.room_id == id)
            && let Some(invite) = self.invites.get(&call.event_id)
        {
            return json!({"phase":"incoming","id":invite});
        }
        if updates.room_calls.contains_key(id) || room.has_active_room_call() {
            json!({"phase":"join","canShareCamera":CAMERA})
        } else {
            json!({"phase":"start","canShareCamera":CAMERA})
        }
    }

    // A preview ticket is scoped to the current track selection. It cannot
    // control the call or keep the microphone lease alive.
    pub fn preview(&self, key: &str) -> Result<Value> {
        let active = self.active.as_ref().ok_or(STALE)?;
        let room = &active.room;
        if room.state() != RoomState::Joined
            || !room.encryption_state().is_encrypted()
            || active.state.borrow()["phase"] != "connected"
            || active.preview.has_changed().is_err()
        {
            return Err(STALE);
        }
        let token = Uuid::parse_str(key).map_err(|_| STALE)?;
        let preview = active.preview.borrow();
        let view = preview.as_ref().filter(|p| p.key() == token).ok_or(STALE)?;
        Ok(json!({"pictures":view.poll()}))
    }

    pub fn bar(&mut self, heartbeat: &str) -> Value {
        if let Some(active) = &self.active {
            let mut state = active.snapshot();
            if active.control.is_closed() && state["phase"] != "ended" {
                state = json!({"id":active.id,"phase":"ended","message":LOST});
            }
            if state["phase"] == "ended" {
                self.active = None;
            } else if Uuid::parse_str(heartbeat).ok() == Some(active.id) {
                active.pulse.send_replace(Instant::now());
            }
            return state;
        }
        let updates = self.updates.borrow();
        for call in &updates.incoming_calls {
            if let Some(id) = self.invites.get(&call.event_id) {
                return json!({"phase":"incoming","id":id,"label":crate::history::safe_label(&call.room_name)});
            }
        }
        Value::Null
    }

    pub fn control(&self, key: &str, offline: bool) -> Result<Value> {
        let (op, id) = command(key)?;
        let active = self.active.as_ref().filter(|a| a.id == id).ok_or(STALE)?;
        let action = match op {
            "end" => Control::End,
            "mute" => Control::Muted(true),
            "unmute" if offline => return Err(OFFLINE),
            "unmute" if active.state.borrow()["phase"] == "connected" => Control::Muted(false),
            op if op.starts_with("camera-") => {
                camera_control(op, &active.state.borrow(), offline, now_ms())?
            }
            _ => return Err(STALE),
        };
        active.control.try_send(action).map_err(|_| STALE)?;
        Ok(json!({"ok":true}))
    }

    pub async fn begin(
        &mut self,
        room: Room,
        key: Uuid,
        peer: &str,
        label: &str,
        arg: &str,
        offline: bool,
    ) -> Result<Value> {
        if offline {
            return Err(OFFLINE);
        }
        if !room.encryption_state().is_encrypted() || room.state() != RoomState::Joined {
            return Err(STALE);
        }
        let (op, token) = command(arg)?;
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.state.borrow()["phase"] != "ended")
        {
            return Err(BUSY);
        }
        let id = room.room_id().as_str();
        let current = self.panel(&room);
        if op == "decline" || op == "answer" {
            let invite = self.invitation(token)?;
            if invite.room_id != id {
                return Err(STALE);
            }
            if op == "decline" {
                timeout(
                    Duration::from_secs(5),
                    self.sdk.decline_call_notification(&invite),
                )
                .await
                .map_err(|_| "No confirmation of the decline. Check the room.")?
                .map_err(failure)?;
                self.invites.remove(&invite.event_id);
                return Ok(json!({"ok":true}));
            }
        } else if key != token || !matches!(op, "start" | "join") {
            return Err(STALE);
        }
        if current["phase"] != if op == "answer" { "incoming" } else { op } {
            return Err(STALE);
        }
        let microphone = cerebro_core::microphone::acquire()?;
        let (state, status) = watch::channel(json!({"phase":"starting","muted":true}));
        let (send, control) = mpsc::channel(4);
        let (pulse, alive) = watch::channel(Instant::now());
        let (preview, pictures) = watch::channel(None);
        let active = Active {
            captions: captions::Captions::listen(&room, peer),
            id: Uuid::new_v4(),
            preview: pictures,
            room: room.clone(),
            label: crate::history::safe_label(label),
            state: status,
            control: send,
            pulse,
        };
        let reply = active.snapshot();
        self.active = Some(active);
        let session = Session {
            sdk: self.sdk.clone(),
            preview,
            state,
            control,
            alive,
            room,
            peer: peer.to_owned(),
            _microphone: microphone,
        };
        let ring = op == "start" && peer != session.room.own_user_id().as_str();
        tokio::spawn(session.run(ring));
        Ok(reply)
    }
}

struct Session {
    sdk: CallClient,
    preview: watch::Sender<Option<Preview>>,
    state: watch::Sender<Value>,
    control: mpsc::Receiver<Control>,
    alive: watch::Receiver<Instant>,
    room: Room,
    peer: String,
    _microphone: std::fs::File,
}

// A call starts with capture off. Discard redundant controls during
// setup without restarting the join or resetting its deadline.
async fn cancelled(control: &mut mpsc::Receiver<Control>) {
    while let Some(command) = control.recv().await {
        if command == Control::End {
            break;
        }
    }
}

async fn lost(mut pulse: watch::Receiver<Instant>) {
    loop {
        let until = *pulse.borrow_and_update() + LEASE;
        if !matches!(
            tokio::time::timeout_at(until, pulse.changed()).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
}

// Matrix keeps device memberships after a client disconnects. The call driver
// fills connection_quality only for participants present in the LiveKit room.
fn peer_count(people: &[Participant], own: &str, peer: &str) -> Result<usize> {
    let mut peers = HashSet::new();
    for participant in people {
        if participant.user_id == own {
            continue;
        }
        if !peer.is_empty() && participant.user_id != peer {
            return Err(STALE);
        }
        if participant.connection_quality.is_some() {
            peers.insert(participant.user_id.as_str());
        }
    }
    Ok(peers.len())
}

// Match the call driver's 45 s transport recovery window. A remote device
// that crashes may leave an otherwise valid MatrixRTC membership for hours.
#[derive(Default)]
struct DirectPeer {
    joined: bool,
    deadline: Option<Instant>,
}

impl DirectPeer {
    fn update(&mut self, phase: &str, peers: usize, member: bool, now: Instant) {
        self.joined |= peers > 0;
        if !self.joined || peers > 0 || phase != "connected" {
            self.deadline = None;
        } else if !member {
            self.deadline = Some(now);
        } else {
            self.deadline.get_or_insert(now + Duration::from_secs(45));
        }
    }
}

impl Session {
    async fn run(mut self, ring: bool) {
        let outcome = self.connect(ring).await;
        let message = match outcome {
            Ok(note) | Err(note) => note,
        };
        self.state
            .send_replace(json!({"phase":"ended", "message":message}));
    }

    async fn connect(&mut self, ring: bool) -> Result<&'static str> {
        let id = self.room.room_id().as_str();
        // On cancellation during join or ring, Signalling::drop sends a
        // bounded leave and retains the device reservation during cleanup.
        let start = async {
            let speaker = tokio::task::spawn_blocking(speaker::Speaker::open)
                .await
                .map_err(|_| "Could not start desktop audio.")??;
            let mut call = self.sdk.join_audio(id).await.map_err(failure)?;
            if ring && let Err(e) = call.ring(false).await {
                let _ = call.leave().await;
                return Err(failure(e));
            }
            Ok((call.drive(), speaker))
        };
        let (mut handle, speaker) = tokio::select! {
            biased;
            _ = cancelled(&mut self.control) => return Ok("Call cancelled."),
            _ = lost(self.alive.clone()) => return Err(LOST),
            result = timeout(Duration::from_secs(45), start) => result.map_err(|_| "Call setup timed out.")??,
        };
        let end = self.drive(&mut handle, Some(speaker)).await;
        self.preview.send_replace(None);
        // Dropping a handle also aborts its driver. Bound the time capture
        // can survive a stuck server or an unresponsive audio device.
        if !matches!(handle.updates.borrow().phase, CallPhase::Ended(_)) {
            let _ = handle.control(NativeControl::Muted(true));
            let _ = timeout(Duration::from_secs(3), handle.leave()).await;
        }
        end
    }

    async fn drive(
        &mut self,
        handle: &mut CallHandle,
        mut speaker: Option<speaker::Speaker>,
    ) -> Result<&'static str> {
        let mut direct = DirectPeer::default();
        let mut last = Value::Null;
        let mut reconnecting = false;
        let missing = lost(self.alive.clone());
        tokio::pin!(missing);
        loop {
            let state = handle.updates.borrow_and_update().clone();
            if !state.local.muted {
                // The SDK has confirmed capture and now holds the audio device.
                drop(speaker.take());
            } else if let Some(output) = &speaker {
                // A newer control can replace the failed unmute's snapshot.
                output.ensure_listen_only();
            }
            let phase = match state.phase {
                CallPhase::Starting | CallPhase::Joining => "starting",
                CallPhase::Connected => "connected",
                CallPhase::Ringing { .. } => "ringing",
                CallPhase::Reconnecting => "reconnecting",
                CallPhase::Ended(reason) => {
                    return Ok(state.error.map(failure).unwrap_or_else(|| finished(reason)));
                }
            };
            let own = self.room.own_user_id().as_str();
            let peers = peer_count(&state.participants, own, &self.peer)?;
            if self.room.state() != RoomState::Joined
                || !self.room.encryption_state().is_encrypted()
            {
                return Err(STALE);
            }
            if !self.peer.is_empty() {
                let member = state.participants.iter().any(|p| p.user_id == self.peer);
                let now = Instant::now();
                direct.update(phase, peers, member, now);
                if direct.deadline.is_some_and(|at| at <= now) {
                    return Ok("Call ended.");
                }
            }
            if phase == "reconnecting" && !reconnecting && !state.local.muted {
                handle
                    .control(NativeControl::Muted(true))
                    .map_err(failure)?;
            }
            if CAMERA && state.local.video && (phase != "connected" || peers == 0) {
                handle
                    .control(NativeControl::Video(false))
                    .map_err(failure)?;
            }
            reconnecting = phase == "reconnecting";
            if phase == "connected" && peers > 0 {
                Preview::update(&self.preview, &state, &handle.video_tracks());
            } else {
                self.preview.send_replace(None);
            }
            let mut message = state.error.map(failure);
            if message.is_none() && phase == "connected" && peers > 0 {
                if state
                    .participants
                    .iter()
                    .any(|p| p.user_id != own && p.connection_quality.is_some() && p.media_blocked)
                {
                    message = Some("Unencrypted media blocked.");
                } else if handle.keys_received() == 0 {
                    message = Some("Waiting for a call key…");
                }
            }
            let mut view = json!({"phase":phase,"muted":state.local.muted,"peers":peers,
                "message":message});
            if CAMERA {
                view["camera"] = json!(state.local.video);
            }
            if view != last {
                self.state.send_replace(view.clone());
                last = view;
            }
            tokio::select! {
                biased;
                _ = &mut missing => return Err(LOST),
                _ = tokio::time::sleep_until(direct.deadline.unwrap_or_else(Instant::now)),
                    if direct.deadline.is_some() => return Ok("Call ended."),
                action = self.control.recv() => match action {
                    None | Some(Control::End) => return Ok("Call ended."),
                    Some(Control::Muted(value)) if value || phase == "connected" => {
                        handle.control(NativeControl::Muted(value)).map_err(failure)?;
                    }
                    Some(Control::Camera(on)) if CAMERA && (!on || (phase=="connected" && peers>0 && !state.local.video)) => {
                        handle.control(NativeControl::Video(on)).map_err(failure)?;
                    }
                    _ => {}
                },
                change = handle.updates.changed() => {change.map_err(|_| LOST)?;}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_peer_can_reconnect_but_a_stale_membership_cannot_keep_the_call_open() {
        let mut peer = DirectPeer::default();
        let start = Instant::now();
        peer.update("connected", 0, true, start);
        assert_eq!(peer.deadline, None);
        peer.update("connected", 1, true, start);
        peer.update("connected", 0, true, start);
        let later = start + Duration::from_secs(5);
        peer.update("connected", 0, true, later);
        assert_eq!(peer.deadline, Some(start + Duration::from_secs(45)));
        peer.update("connected", 1, true, later);
        assert_eq!(peer.deadline, None);
        peer.update("reconnecting", 0, false, later);
        assert_eq!(peer.deadline, None);
        peer.update("connected", 0, false, later);
        assert_eq!(peer.deadline, Some(later));
    }

    #[test]
    fn counts_connected_people_once_across_devices() {
        use twayblade_core::calls::ConnectionQuality;
        let member = |user: &str, device: &str, connected: bool| Participant {
            user_id: user.into(),
            device_id: device.into(),
            id: format!("{user}:{device}"),
            speaking: None,
            playback: Default::default(),
            connection_quality: connected.then_some(ConnectionQuality::Good),
            display_name: None,
            muted: None,
            video: None,
            media_blocked: false,
            screen: false,
        };
        let mut people = vec![
            member("me", "desktop", false),
            member("me", "phone", false),
            member("other", "old", false),
        ];
        let dm = |people: &[Participant]| peer_count(people, "me", "other");
        assert_eq!(dm(&people), Ok(0));
        people.push(member("other", "current", true));
        assert_eq!(dm(&people), Ok(1));
        people.push(member("other", "tablet", true));
        people.push(member("me", "second", true));
        assert_eq!(dm(&people), Ok(1));
        people.push(member("third", "laptop", true));
        assert_eq!(dm(&people), Err(STALE));
        assert_eq!(peer_count(&people, "me", ""), Ok(2));
    }

    #[test]
    fn queued_calls_expire_before_the_ui_timeout() {
        assert_eq!(check_click(&json!(500), 10_500), Ok(()));
        for issued in [Value::Null, json!(499), json!(10_501)] {
            assert_eq!(check_click(&issued, 10_500), Err(STALE));
        }
    }

    #[tokio::test]
    async fn setup_waits_for_end_or_disconnect() {
        let (tx, mut rx) = mpsc::channel(4);
        for action in [Control::Muted(true), Control::Camera(false), Control::End] {
            assert!(tx.try_send(action).is_ok());
        }
        cancelled(&mut rx).await;
        assert!(rx.is_empty(), "an earlier control cancelled the call");
        drop(tx);
        cancelled(&mut rx).await;
    }

    #[test]
    fn control_requires_a_local_call_id() {
        let token = Uuid::new_v4();
        assert_eq!(command(&format!("end:{token}")), Ok(("end", token)));
        for value in ["end", "end:", "unmute:wrong", "mute:one:two"] {
            assert!(command(value).is_err());
        }
    }

    #[test]
    fn camera_requires_opt_in_a_peer_and_a_fresh_click() {
        let mut state = json!({"phase":"connected","peers":1,"camera":false});
        let on = "camera-on-1000";
        assert_eq!(camera_control(on, &state, false, 1000).is_ok(), CAMERA);
        assert!(camera_control(on, &state, true, 1001).is_err());
        assert!(camera_control(on, &state, false, 11001).is_err());
        assert!(camera_control(on, &state, false, 999).is_err());
        state["peers"] = json!(0);
        assert!(camera_control(on, &state, false, 1001).is_err());
        state["peers"] = json!(1);
        state["phase"] = json!("reconnecting");
        assert!(camera_control(on, &state, false, 1001).is_err());
        assert_eq!(
            camera_control("camera-off", &state, true, 1001).is_ok(),
            CAMERA
        );
    }

    #[tokio::test]
    async fn expired_or_closed_bar_cancels_capture() {
        let (tx, rx) = watch::channel(Instant::now() - LEASE);
        assert!(timeout(Duration::from_secs(1), lost(rx)).await.is_ok());
        let rx = tx.subscribe();
        tx.send_replace(Instant::now());
        drop(tx);
        assert!(timeout(Duration::from_secs(1), lost(rx)).await.is_ok());
    }
}
