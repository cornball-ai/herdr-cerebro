// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A dedicated Matrix participant for a one-to-one voice agent. No terminal,
//! login, device capture or transcription policy lives in the media adapter.
use super::{
    CallClient, CallError, CallHandle, CallPhase, CallState,
    native::{Member, members},
};
use matrix_sdk::{
    Room,
    ruma::{OwnedDeviceId, OwnedUserId, RoomId},
};
use std::borrow::Cow;
use tokio::sync::broadcast;
use twayblade_media::livekit::webrtc::{
    audio_frame::AudioFrame,
    audio_source::{AudioSourceOptions, RtcAudioSource, native::NativeAudioSource},
};

/// Supply these values from the operator's approved device, never from the
/// incoming invitation. A Matrix user ID alone cannot authorize agent input.
#[derive(Clone)]
pub struct AgentCaller {
    pub user: OwnedUserId,
    pub device: OwnedDeviceId,
    pub ed25519: String,
}

impl AgentCaller {
    pub(super) async fn check(&self, room: &Room, current: &[Member]) -> Result<(), CallError> {
        if self.user == room.own_user_id() {
            return Err(CallError::KeyRejected);
        }
        let client = room.client();
        let mut others = current.iter().filter(|m| {
            m.user_id != room.own_user_id()
                || Some(m.device_id.as_str()) != client.device_id().map(|d| d.as_str())
        });
        let Some(caller) = others.next() else {
            return Err(CallError::SessionClosed);
        };
        if caller.user_id != self.user
            || caller.device_id != self.device.as_str()
            || others.next().is_some()
            || client.is_user_ignored(&self.user).await
        {
            return Err(CallError::KeyRejected);
        }
        let device = client
            .encryption()
            .get_device(&self.user, &self.device)
            .await
            .map_err(|_| CallError::KeyRejected)?
            .ok_or(CallError::KeyRejected)?;
        if device.is_deleted()
            || device.is_blacklisted()
            || device
                .ed25519_key()
                .is_none_or(|key| key.to_base64() != self.ed25519)
        {
            return Err(CallError::KeyRejected);
        }
        Ok(())
    }
}

pub struct AgentCall {
    handle: CallHandle,
    input: broadcast::Receiver<(std::time::Instant, Vec<i16>)>,
    output: NativeAudioSource,
}

impl CallClient {
    /// Answer only after an explicit decision by the agent's owner. The caller
    /// must already be in this room's encrypted call. Never auto-join on sync.
    pub async fn answer_agent(
        &self,
        room: &str,
        caller: AgentCaller,
    ) -> Result<AgentCall, CallError> {
        let id = RoomId::parse(room).map_err(|_| CallError::InvalidRoom)?;
        let target = self.client.get_room(&id).ok_or(CallError::InvalidRoom)?;
        // A fresh SDK login may not yet have queried the caller's keys.
        // Refresh the approved account only, before advertising membership.
        self.client
            .encryption()
            .request_user_identity(&caller.user)
            .await
            .map_err(|_| CallError::KeyRejected)?;
        caller.check(&target, &members(&target).await?).await?;
        let mut call = self.join_audio(room).await?;
        // Auto-subscribe is off. Only drive() below can distribute keys,
        // select tracks or process a queued media event.
        if let Err(error) = async { caller.check(&target, &members(&target).await?).await }.await {
            let _ = call.leave().await;
            return Err(error);
        }
        call.agent_caller = Some(caller);
        let output = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 1, 40);
        let input = call.media.agent_input();
        if let Err(error) = call
            .media
            .publish_audio(RtcAudioSource::Native(output.clone()))
            .await
        {
            let _ = call.leave().await;
            return Err(error.into());
        }
        call.state.local.muted = false;
        call.state.muted = Some(false);
        Ok(AgentCall {
            handle: call.drive(),
            input,
            output,
        })
    }
}

impl AgentCall {
    pub fn state(&self) -> CallState {
        self.handle.updates.borrow().clone()
    }

    /// One decoded mono PCM frame at 16 kHz, ready for private speech recognition.
    pub async fn hear(&mut self) -> Option<Vec<i16>> {
        loop {
            if matches!(
                self.handle.updates.borrow_and_update().phase,
                CallPhase::Ended(_)
            ) {
                return None;
            }
            tokio::select! {
                biased;
                status = self.handle.updates.changed() => { status.ok()?; }
                frame = self.input.recv() => {
                    let (at, samples) = match frame {
                        Ok(frame) => frame,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => return None,
                    };
                    if !self.input.is_closed() && at.elapsed() <= std::time::Duration::from_millis(250)
                        && self.handle.updates.borrow().phase == CallPhase::Connected {
                        return Some(samples);
                    }
                }
            }
        }
    }

    /// Feed one 10 ms mono PCM frame at the speech synthesizer's 24 kHz.
    /// Double the sample rate for WebRTC without buffering a whole utterance.
    pub async fn speak(&self, samples: &[i16; 240]) -> Result<(), CallError> {
        if self.handle.keys_received() == 0
            || self.handle.updates.borrow().phase != CallPhase::Connected
        {
            return Err(CallError::ControlUnavailable);
        }
        let mut data = [0i16; 480];
        for (pair, sample) in data.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
            pair.fill(*sample);
        }
        self.output
            .capture_frame(&AudioFrame {
                data: Cow::Borrowed(&data),
                sample_rate: 48000,
                num_channels: 1,
                samples_per_channel: 480,
            })
            .await
            .map_err(|_| CallError::TransportFailed)
    }

    pub fn interrupt(&self) {
        self.output.clear_buffer();
    }

    pub async fn leave(mut self) -> Result<(), CallError> {
        self.interrupt();
        self.handle.leave().await
    }
}
