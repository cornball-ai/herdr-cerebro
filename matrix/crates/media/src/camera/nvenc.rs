// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Optional H.264 camera sender. Only the capture thread touches the encoder.
use livekit::webrtc::{
    video_frame::{
        EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame, I420Buffer, VideoBuffer,
    },
    video_source::{EncodedRateControl, VideoResolution, native::NativeVideoSource},
};
use shiguredo_nvcodec::{
    BufferFormat, CodecConfig, EncodeOptions, EncodedFrame, Encoder, EncoderConfig, Error,
    FnEncodeHandler, H264EncoderConfig, H264Profile, PictureType, Preset, RateControlMode,
    ReconfigureParams, TuningInfo,
};
use std::{sync::mpsc, time::Duration};

const INITIAL_BPS: u32 = 800_000;
const MAX_FPS: u32 = 30;

// nvcodec 2026.3.0 asks its own LazyLock for an error description when
// cuInit fails. That waits on itself with a driver present but no GPU.
// Remove this check once the no-device test passes without it upstream.
#[allow(unsafe_code, reason = "one documented CUDA driver initialization call")]
fn initialized_driver() -> Option<libloading::Library> {
    // SAFETY: the same system driver and ABI as nvcodec. cuInit takes
    // unsigned flags (must be zero), returns CUresult and is idempotent.
    // Keep the library loaded until nvcodec has acquired its own handle.
    unsafe {
        let driver = libloading::Library::new("libcuda.so.1").ok()?;
        let init = driver
            .get::<unsafe extern "C" fn(u32) -> u32>(b"cuInit\0")
            .ok()?;
        (init(0) == 0).then_some(driver)
    }
}

struct Rate {
    bps: u32,
    fps: u32,
    last: Option<i64>,
    need_key: bool,
    starting: bool,
}

impl Default for Rate {
    fn default() -> Self {
        Self {
            bps: INITIAL_BPS,
            fps: MAX_FPS,
            last: None,
            need_key: true,
            starting: true,
        }
    }
}

impl Rate {
    fn update(&mut self, target: EncodedRateControl) -> Option<ReconfigureParams> {
        let bps = target.target_bitrate_bps.min(8_000_000) as u32;
        if bps == 0 || !target.framerate_fps.is_finite() || target.framerate_fps <= 0.0 {
            self.bps = 0;
            self.need_key = true;
            return None;
        }
        let fps = (target.framerate_fps.round() as u32).clamp(1, MAX_FPS);
        self.starting = false;
        if (bps, fps) == (self.bps, self.fps) {
            return None;
        }
        self.bps = bps;
        self.fps = fps;
        Some(ReconfigureParams {
            average_bitrate: Some(bps),
            max_bitrate: Some(bps),
            framerate_num: Some(fps),
            framerate_den: Some(1),
            ..Default::default()
        })
    }

    fn options(&mut self, timestamp: i64, request: bool) -> Option<EncodeOptions> {
        self.need_key |= request;
        // Keep feeding IDRs until WebRTC actually starts consuming the source.
        // Drop before encoding so no dependent frame ever loses its reference.
        if self.bps == 0
            || self.last.is_some_and(|last| {
                timestamp.saturating_sub(last) < 1_000_000 / i64::from(self.fps) - 1_000
            })
        {
            return None;
        }
        self.last = Some(timestamp);
        let key = self.starting || self.need_key;
        self.need_key = false;
        Some(EncodeOptions {
            force_idr: key,
            output_spspps: key,
            force_intra: false,
        })
    }
}

pub(super) struct Sender {
    pub source: NativeVideoSource,
    resolution: VideoResolution,
    codec: Encoder<FnEncodeHandler<()>>,
    frames: mpsc::Receiver<Result<EncodedFrame<()>, Error>>,
    pixels: Vec<u8>,
    rate: Rate,
}

impl Sender {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if !super::convert::dimensions_ok(width, height) {
            return None;
        }
        let _driver = initialized_driver()?;
        let (tx, frames) = mpsc::sync_channel(1);
        let codec = Encoder::new(
            EncoderConfig {
                codec: CodecConfig::H264(H264EncoderConfig {
                    profile: Some(H264Profile::Baseline),
                    idr_period: Some(60),
                }),
                width,
                height,
                max_encode_width: None,
                max_encode_height: None,
                framerate_num: MAX_FPS,
                framerate_den: 1,
                average_bitrate: Some(INITIAL_BPS),
                preset: Preset::P3,
                tuning_info: TuningInfo::LOW_LATENCY,
                rate_control_mode: RateControlMode::Cbr,
                gop_length: Some(60),
                frame_interval_p: 1,
                buffer_format: BufferFormat::Iyuv,
                device_id: 0,
            },
            FnEncodeHandler::new(move |frame| {
                let _ = tx.try_send(frame);
            }),
        )
        .ok()?;
        let resolution = VideoResolution { width, height };
        Some(Self {
            source: NativeVideoSource::new_encoded(resolution.clone()),
            resolution,
            codec,
            frames,
            pixels: Vec::with_capacity(width as usize * height as usize * 3 / 2),
            rate: Rate::default(),
        })
    }

    pub fn send(&mut self, image: &I420Buffer, timestamp_us: i64) -> Result<(), ()> {
        if let Some(rate) = self.source.take_rate_control_request()
            && let Some(params) = self.rate.update(rate)
        {
            self.codec.reconfigure(params).map_err(|_| ())?;
        }
        let Some(options) = self
            .rate
            .options(timestamp_us, self.source.take_keyframe_request())
        else {
            return Ok(());
        };
        let (width, height) = (self.resolution.width, self.resolution.height);
        if (image.width(), image.height()) != (width, height) {
            return Err(());
        }
        pack(image, &mut self.pixels);
        // The driver binding queues jobs. Keep at most one outstanding frame.
        self.codec
            .encode(&self.pixels, &options, ())
            .map_err(|_| ())?;
        let packet = self
            .frames
            .recv_timeout(Duration::from_millis(750))
            .map_err(|_| ())?
            .map_err(|_| ())?;
        let frame_type = match packet.picture_type() {
            PictureType::Idr => EncodedFrameType::Key,
            PictureType::Skipped => {
                self.rate.need_key = true;
                return Ok(());
            }
            _ => EncodedFrameType::Delta,
        };
        if !self.source.capture_encoded_frame(&EncodedVideoFrame {
            codec: EncodedVideoCodec::H264,
            payload: packet.data(),
            timestamp_us,
            frame_type,
            resolution: self.resolution.clone(),
            frame_metadata: None,
        }) {
            self.rate.need_key = true;
        }
        Ok(())
    }
}

fn pack(image: &I420Buffer, dst: &mut Vec<u8>) {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let (y, u, v) = image.data();
    let (sy, su, sv) = image.strides();
    dst.clear();
    for (plane, stride, rows, cols) in [(y, sy, h, w), (u, su, h / 2, w / 2), (v, sv, h / 2, w / 2)]
    {
        for row in plane.chunks(stride as usize).take(rows) {
            dst.extend_from_slice(&row[..cols]);
        }
    }
}

#[cfg(test)]
mod loopback;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_pause_and_rate_limited_keyframe() {
        let mut rate = Rate::default();
        for now in [0, 40_000, 80_000] {
            assert!(rate.options(now, false).unwrap().force_idr);
        }
        let target = |bps| EncodedRateControl {
            target_bitrate_bps: bps,
            framerate_fps: 10.0,
        };
        assert_eq!(
            rate.update(target(450_000)).unwrap().average_bitrate,
            Some(450_000)
        );
        assert!(rate.update(target(450_000)).is_none());
        assert!(!rate.options(180_000, false).unwrap().force_idr);
        assert!(rate.options(190_000, true).is_none());
        assert!(rate.options(280_000, false).unwrap().output_spspps);
        rate.update(target(0));
        assert!(rate.options(380_000, true).is_none());
        rate.update(target(450_000));
        assert!(rate.options(390_000, false).unwrap().force_idr);
    }

    #[test]
    fn planar_input_and_invalid_dimensions() {
        assert!(Sender::new(1, 3).is_none());
        let mut frame = I420Buffer::new(4, 2);
        let (y, u, v) = frame.data_mut();
        y.fill(5);
        u.fill(25);
        v.fill(31);
        let mut pixels = vec![0; 2];
        pack(&frame, &mut pixels);
        assert_eq!(pixels, [5, 5, 5, 5, 5, 5, 5, 5, 25, 25, 31, 31]);
    }

    #[test]
    #[ignore = "run with CUDA_VISIBLE_DEVICES=-1 to check the software fallback"]
    fn no_device_selects_raw_video() {
        assert_eq!(std::env::var("CUDA_VISIBLE_DEVICES").as_deref(), Ok("-1"));
        assert!(Sender::new(320, 240).is_none());
        assert_eq!(
            crate::camera_options(false).video_codec,
            crate::VideoCodec::VP8
        );
    }

    #[test]
    #[ignore = "requires an NVIDIA GPU with an NVENC driver"]
    fn gpu_camera_frames() {
        let mut sender = Sender::new(320, 240).expect("create NVENC encoder");
        let mut frame = I420Buffer::new(320, 240);
        let (y, u, v) = frame.data_mut();
        y.fill(80);
        u.fill(128);
        v.fill(128);
        for index in 1..=8 {
            sender
                .send(&frame, index * 100_000)
                .expect("send synthetic frame");
        }
    }
}
