// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::Sender;
use livekit::webrtc::{
    native::frame_cryptor::{
        EncryptionAlgorithm, EncryptionState, FrameCryptor, KeyDerivationAlgorithm, KeyProvider,
        KeyProviderOptions,
    },
    peer_connection_factory::native::PeerConnectionFactoryExt,
    prelude::*,
    stats::RtcStats,
    video_stream::native::NativeVideoStream,
};
use std::{sync::mpsc, time::Duration};
use tokio::time::sleep;

/// No STUN, TURN, Matrix account, microphone or camera.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an NVIDIA GPU, NVENC driver and local WebRTC sockets"]
async fn synthetic_h264() {
    tokio::time::timeout(Duration::from_secs(15), run())
        .await
        .unwrap();
}

// Same per-participant settings as matrix_key_provider(), independent peers.
fn keys() -> KeyProvider {
    let provider = KeyProvider::new(KeyProviderOptions {
        shared_key: false,
        ratchet_window_size: 10,
        ratchet_salt: b"LKFrameEncryptionKey".to_vec(),
        failure_tolerance: -1,
        key_ring_size: 256,
        key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
    });
    assert!(provider.set_key("camera".into(), 7, vec![42; 16]));
    provider
}

fn enable(cryptor: &FrameCryptor) -> mpsc::Receiver<EncryptionState> {
    let (tx, rx) = mpsc::channel();
    cryptor.on_state_change(Some(Box::new(move |_, state| {
        let _ = tx.send(state);
    })));
    cryptor.set_key_index(7);
    cryptor.set_enabled(true);
    assert!(cryptor.enabled());
    rx
}

async fn run() {
    let factory = PeerConnectionFactory::default();
    let mut encoder = Sender::new(320, 240).expect("open NVENC");
    let options = crate::camera_options(true);
    assert!(!options.simulcast);
    assert_eq!(options.video_encoder, VideoEncoderBackend::PreEncoded);
    let mut cfg = RtcConfiguration::default();
    assert!(cfg.ice_servers.is_empty());
    cfg.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
    let a = factory.create_peer_connection(cfg.clone()).unwrap();
    let b = factory.create_peer_connection(cfg).unwrap();
    let (ta, ra) = mpsc::channel();
    let (tb, rb) = mpsc::channel();
    a.on_ice_candidate(Some(Box::new(move |x| {
        let _ = ta.send(x);
    })));
    b.on_ice_candidate(Some(Box::new(move |x| {
        let _ = tb.send(x);
    })));
    let track = factory.create_video_track("test", encoder.source.clone());
    let tx = a
        .add_transceiver(
            MediaStreamTrack::Video(track),
            RtpTransceiverInit {
                direction: RtpTransceiverDirection::SendOnly,
                stream_ids: vec!["synthetic".to_owned()],
                send_encodings: vec![],
            },
        )
        .unwrap();
    tx.sender().set_video_encoder_backend(options.video_encoder);
    let mut codecs = factory.get_rtp_sender_capabilities(MediaType::Video).codecs;
    codecs.retain(|c| {
        c.mime_type.eq_ignore_ascii_case("video/H264")
            && c.sdp_fmtp_line
                .as_deref()
                .is_some_and(|f| f.contains("packetization-mode=1"))
    });
    assert!(!codecs.is_empty());
    tx.set_codec_preferences(codecs).unwrap();
    let offer = a.create_offer(OfferOptions::default()).await.unwrap();
    a.set_local_description(offer.clone()).await.unwrap();
    b.set_remote_description(offer).await.unwrap();
    let answer = b.create_answer(AnswerOptions::default()).await.unwrap();
    b.set_local_description(answer.clone()).await.unwrap();
    a.set_remote_description(answer).await.unwrap();
    let Some(MediaStreamTrack::Video(remote)) = b.transceivers()[0].receiver().track() else {
        panic!("no remote video")
    };
    let _sink = NativeVideoStream::new(remote);
    let encrypt = FrameCryptor::new_for_rtp_sender(
        &factory,
        "camera".into(),
        EncryptionAlgorithm::AesGcm,
        keys(),
        tx.sender(),
    );
    let decrypt = FrameCryptor::new_for_rtp_receiver(
        &factory,
        "camera".into(),
        EncryptionAlgorithm::AesGcm,
        keys(),
        b.transceivers()[0].receiver(),
    );
    let sending = enable(&encrypt);
    let receiving = enable(&decrypt);
    for _ in 0..120 {
        for x in ra.try_iter() {
            b.add_ice_candidate(x).await.unwrap();
        }
        for x in rb.try_iter() {
            a.add_ice_candidate(x).await.unwrap();
        }
        if a.connection_state() == PeerConnectionState::Connected
            && b.connection_state() == PeerConnectionState::Connected
        {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(a.connection_state(), PeerConnectionState::Connected);
    assert_eq!(b.connection_state(), PeerConnectionState::Connected);

    let mut frame = I420Buffer::new(320, 240);
    let (y, u, v) = frame.data_mut();
    y.fill(40);
    u.fill(128);
    v.fill(128);
    // WebRTC needs frames to establish its initial rate. Measure these separately.
    for i in 1..=10 {
        encoder.send(&frame, i * 100_000).unwrap();
        sleep(Duration::from_millis(100)).await;
        if !encoder.rate.starting {
            break;
        }
    }
    assert!(!encoder.rate.starting, "no WebRTC rate feedback");
    sleep(Duration::from_millis(300)).await;
    let before = counts(&b).await;
    let mut expected = 0;
    for i in 1..=20 {
        if i == 1 || i == 11 {
            encoder.rate.need_key = true;
        }
        frame.data_mut().0.fill(40 + i as u8 * 5);
        let stamp = 2_000_000 + i * 100_000;
        encoder.send(&frame, stamp).unwrap();
        if encoder.rate.last == Some(stamp) {
            expected += 1;
        }
        sleep(Duration::from_millis(100)).await;
    }
    sleep(Duration::from_millis(600)).await;
    let after = counts(&b).await;
    let decoded = after.0 - before.0;
    let keys = after.1 - before.1;
    for states in [sending, receiving] {
        let changes: Vec<_> = states.try_iter().collect();
        println!("frame encryption states {changes:?}");
        assert!(changes.contains(&EncryptionState::Ok));
        assert!(
            changes
                .iter()
                .all(|s| matches!(s, EncryptionState::New | EncryptionState::Ok))
        );
    }
    println!("setup {before:?}, submitted {expected}, decoded {decoded}, IDRs {keys}");
    assert!(expected >= 8 && keys >= 2);
    assert_eq!(decoded, expected);
    a.close();
    b.close();
}

async fn counts(peer: &PeerConnection) -> (u32, u32) {
    for stats in peer.get_stats().await.unwrap() {
        if let RtcStats::InboundRtp(x) = stats {
            return (x.inbound.frames_decoded, x.inbound.key_frames_decoded);
        }
    }
    (0, 0)
}
