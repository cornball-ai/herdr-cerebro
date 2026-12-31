// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! LiveKit 0.10.1's PlatformAudio opens both input and output. A listener needs
//! hardware playout while recording stays off until the first unmute.
use std::sync::Arc;
use twayblade_media::livekit::{
    rtc_engine::lk_runtime::LkRuntime,
    webrtc::peer_connection_factory::native::PeerConnectionFactoryExt,
};

pub(super) struct Speaker(Arc<LkRuntime>);

impl Speaker {
    pub(super) fn open() -> Result<Self, &'static str> {
        let runtime = LkRuntime::instance();
        let factory = runtime.pc_factory();
        // Allow brief overlap with the previous driver's asynchronous teardown.
        // This runs on a blocking worker. Never change another owner's mode.
        for _ in 0..10 {
            if factory.platform_adm_ref_count() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if factory.platform_adm_ref_count() != 0 {
            return Err("Another call is using desktop audio.");
        }
        // The SDK remembers the recording flag even after releasing its last
        // device. Reset it before acquisition can restart a previous input.
        factory.set_adm_recording_enabled(false);
        if !factory.acquire_platform_adm() {
            return Err("Could not open the desktop speaker. Check your audio output.");
        }
        let speaker = Self(runtime);
        let factory = speaker.0.pc_factory();
        if factory.playout_devices() <= 0 {
            return Err("No desktop audio output available. Check your speakers.");
        }
        factory.set_adm_playout_enabled(true);
        Ok(speaker)
    }

    pub(super) fn ensure_listen_only(&self) {
        // A failed first publish drops PlatformAudio but leaves its recording
        // flag on. Restore listen-only mode if we are the remaining owner.
        let factory = self.0.pc_factory();
        if factory.adm_recording_enabled() && factory.platform_adm_ref_count() == 1 {
            factory.set_adm_recording_enabled(false);
        }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // After unmute, PlatformAudio owns a second reference. Releasing
        // only ours keeps the existing output stream and echo cancellation.
        self.0.pc_factory().release_platform_adm();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use twayblade_media::livekit::PlatformAudio;

    #[tokio::test]
    #[ignore = "requires an isolated virtual speaker and microphone"]
    async fn output_only_before_unmute_and_after_failed_publish() -> Result<(), &'static str> {
        assert_eq!(
            std::env::var("CEREBRO_TEST_AUDIO").as_deref(),
            Ok("virtual")
        );
        let speaker = Speaker::open()?;
        let runtime = speaker.0.clone();
        let factory = runtime.pc_factory();
        assert!(factory.adm_playout_enabled());
        assert!(!factory.adm_recording_enabled());
        assert!(Speaker::open().is_err());

        let unmute = || PlatformAudio::new().map_err(|_| "No test microphone");
        drop(unmute()?);
        speaker.ensure_listen_only();
        assert!(!factory.adm_recording_enabled());
        assert!(factory.adm_playout_enabled());

        let mic = unmute()?;
        drop(speaker);
        assert_eq!(factory.platform_adm_ref_count(), 1);
        assert!(factory.adm_playout_enabled());
        assert!(factory.adm_recording_enabled());
        drop(mic);
        assert_eq!(factory.platform_adm_ref_count(), 0);
        let next = Speaker::open()?;
        assert!(!factory.adm_recording_enabled());
        drop(next);
        assert_eq!(factory.platform_adm_ref_count(), 0);
        Ok(())
    }
}
