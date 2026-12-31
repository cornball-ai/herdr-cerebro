//! Webcams through Video4Linux2: mmap streaming of YUYV or NV12 frames.
//! V4L2 has no permission prompt; a device the user cannot open reports as
//! unavailable. Cameras that only offer compressed formats (MJPEG) are not
//! supported yet.
use super::convert::{Mode, PixelFormat, choose_mode, nv12_len, yuyv_to_i420};
use super::*;
use livekit::webrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoFrame, VideoRotation},
    video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use v4l::{
    Device, Format, FourCC, buffer::Type, capability::Flags, context::enum_devices,
    framesize::FrameSizeEnum, io::traits::CaptureStream, video::Capture,
};

const YUYV: FourCC = FourCC { repr: *b"YUYV" };
const NV12: FourCC = FourCC { repr: *b"NV12" };

fn is_capture_node(device: &Device) -> bool {
    device
        .query_caps()
        .is_ok_and(|caps| caps.capabilities.contains(Flags::VIDEO_CAPTURE))
}

pub fn devices() -> Vec<crate::Device> {
    let mut found = Vec::new();
    for node in enum_devices() {
        let Ok(device) = Device::with_path(node.path()) else {
            continue;
        };
        let Ok(caps) = device.query_caps() else {
            continue;
        };
        if !caps.capabilities.contains(Flags::VIDEO_CAPTURE) || supported_modes(&device).is_empty()
        {
            continue;
        }
        let Some(id) = node.path().to_str() else {
            continue;
        };
        found.push(crate::Device {
            id: id.to_owned(),
            name: if caps.card.is_empty() {
                id.to_owned()
            } else {
                caps.card
            },
        });
    }
    found
}
pub fn default_device() -> Option<String> {
    devices().into_iter().next().map(|d| d.id)
}

fn supported_modes(device: &Device) -> Vec<Mode> {
    let mut modes = Vec::new();
    let Ok(formats) = device.enum_formats() else {
        return modes;
    };
    for description in formats {
        let format = if description.fourcc == YUYV {
            PixelFormat::Yuyv
        } else if description.fourcc == NV12 {
            PixelFormat::Nv12
        } else {
            continue;
        };
        let Ok(sizes) = device.enum_framesizes(description.fourcc) else {
            continue;
        };
        for size in sizes {
            // A stepwise range is not expanded; ask for 720p when it fits.
            let candidates = match size.size {
                FrameSizeEnum::Discrete(d) => vec![(d.width, d.height)],
                FrameSizeEnum::Stepwise(s) => {
                    if (s.min_width..=s.max_width).contains(&1280)
                        && (s.min_height..=s.max_height).contains(&720)
                    {
                        vec![(1280, 720)]
                    } else {
                        Vec::new()
                    }
                }
            };
            for (width, height) in candidates {
                modes.push(Mode {
                    format,
                    width,
                    height,
                    fps: best_fps(device, description.fourcc, width, height),
                });
            }
        }
    }
    modes
}
fn best_fps(device: &Device, fourcc: FourCC, width: u32, height: u32) -> u32 {
    use v4l::frameinterval::FrameIntervalEnum;
    device
        .enum_frameintervals(fourcc, width, height)
        .map(|intervals| {
            intervals
                .into_iter()
                .filter_map(|i| match i.interval {
                    FrameIntervalEnum::Discrete(f) if f.numerator > 0 => {
                        Some(f.denominator / f.numerator)
                    }
                    _ => None,
                })
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

struct Feed {
    raw: NativeVideoSource,
    #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
    hardware: Option<Hardware>,
}

#[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
#[derive(Clone)]
struct Hardware {
    encoded: NativeVideoSource,
    enabled: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

pub struct Camera {
    feed: Feed,
    stop: Arc<AtomicBool>,
    worker: std::thread::JoinHandle<()>,
}
impl Camera {
    pub(crate) fn finished(&self) -> bool {
        self.worker.is_finished()
    }

    #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
    pub(crate) fn encoded(&self) -> Option<RtcVideoSource> {
        self.feed
            .hardware
            .as_ref()
            .map(|hw| RtcVideoSource::Native(hw.encoded.clone()))
    }

    #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
    pub(crate) fn enable_encoder(&self) {
        if let Some(hw) = &self.feed.hardware {
            hw.enabled.store(true, Ordering::Release);
        }
    }

    #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
    pub(crate) fn take_encoder_failure(&mut self) -> bool {
        self.feed
            .hardware
            .take_if(|hw| hw.failed.load(Ordering::Acquire))
            .is_some()
    }

    pub async fn start(id: &str) -> Result<Self, MediaError> {
        let id = id.to_owned();
        Self::start_with(move |flag, ready| run(&id, flag, ready)).await
    }

    async fn start_with(
        capture: impl FnOnce(Arc<AtomicBool>, mpsc::SyncSender<Result<Feed, MediaError>>)
        + Send
        + 'static,
    ) -> Result<Self, MediaError> {
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let worker = std::thread::Builder::new()
                .name("twayblade-camera".into())
                .spawn(move || {
                    // WebRTC starts a Tokio keepalive when it creates the raw source.
                    let _entered = runtime.enter();
                    capture(flag, ready_tx);
                })
                .map_err(|_| MediaError::DeviceUnavailable)?;
            let feed = ready_rx
                .recv_timeout(Duration::from_secs(15))
                .map_err(|_| MediaError::DeviceUnavailable)??;
            Ok(Self { feed, stop, worker })
        })
        .await
        .map_err(|_| MediaError::DeviceUnavailable)?
    }
}

/// The capture thread owns the device. Bound a stalled V4L2 frame wait so a
/// stop request can still release the camera when frames stop arriving.
fn run(id: &str, stop: Arc<AtomicBool>, ready: mpsc::SyncSender<Result<Feed, MediaError>>) {
    let opened = open(id);
    let (device, format) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let Ok(mut stream) = v4l::io::mmap::Stream::with_buffers(&device, Type::VideoCapture, 4) else {
        let _ = ready.send(Err(MediaError::DeviceUnavailable));
        return;
    };
    stream.set_timeout(Duration::from_secs(3));
    let (width, height) = (format.width, format.height);
    if !convert::dimensions_ok(width, height) {
        let _ = ready.send(Err(MediaError::DeviceUnavailable));
        return;
    }
    let source = NativeVideoSource::new(VideoResolution { width, height }, false);
    #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
    let mut encoder = nvenc::Sender::new(width, height).map(|sender| {
        let hardware = Hardware {
            encoded: sender.source.clone(),
            enabled: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
        };
        (hardware, sender)
    });
    let feed = Feed {
        raw: source.clone(),
        #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
        hardware: encoder.as_ref().map(|(hw, _)| hw.clone()),
    };
    if ready.send(Ok(feed)).is_err() {
        return;
    }
    let clock = Instant::now();
    let stride = format.stride as usize;
    while !stop.load(Ordering::Acquire) {
        let Ok((data, _)) = stream.next() else {
            break;
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        let buffer = if format.fourcc == YUYV {
            yuyv_to_i420(data, stride, format.width, format.height)
        } else {
            nv12_to_i420(data, stride, format.width, format.height)
        };
        let Some(buffer) = buffer else {
            continue;
        };
        let timestamp = clock.elapsed().as_micros() as i64;
        #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
        if let Some((hw, sender)) = &mut encoder
            && hw.enabled.load(Ordering::Acquire)
            && sender.send(&buffer, timestamp).is_err()
        {
            hw.failed.store(true, Ordering::Release);
            encoder = None;
        }
        let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, buffer);
        frame.timestamp_us = timestamp;
        source.capture_frame(&frame);
    }
}

fn nv12_to_i420(data: &[u8], stride: usize, width: u32, height: u32) -> Option<I420Buffer> {
    if data.len() < nv12_len(stride, width, height)? {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let (luma, chroma) = data.split_at(stride * h);
    let mut buffer = I420Buffer::new(width, height);
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    yuv_helper::nv12_to_i420(
        luma,
        stride as u32,
        chroma,
        stride as u32,
        y,
        sy,
        u,
        su,
        v,
        sv,
        w as i32,
        h as i32,
    );
    Some(buffer)
}

fn open(id: &str) -> Result<(Device, Format), MediaError> {
    // Only paths the enumeration could have produced.
    if !id.starts_with("/dev/video") || id.contains("..") {
        return Err(MediaError::DeviceUnavailable);
    }
    let device = Device::with_path(id).map_err(|_| MediaError::DeviceUnavailable)?;
    if !is_capture_node(&device) {
        return Err(MediaError::DeviceUnavailable);
    }
    let mode = choose_mode(&supported_modes(&device)).ok_or(MediaError::DeviceUnavailable)?;
    let fourcc = match mode.format {
        PixelFormat::Yuyv => YUYV,
        PixelFormat::Nv12 => NV12,
    };
    let actual = device
        .set_format(&Format::new(mode.width, mode.height, fourcc))
        .map_err(|_| MediaError::DeviceUnavailable)?;
    // The driver may adjust the request; accept only what can be converted.
    if actual.fourcc != YUYV && actual.fourcc != NV12 {
        return Err(MediaError::DeviceUnavailable);
    }
    Ok((device, actual))
}

impl CaptureSource for Camera {
    fn source(&self) -> RtcVideoSource {
        RtcVideoSource::Native(self.feed.raw.clone())
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
    }
}

#[tokio::test]
async fn detect_capture_exit_without_waiting_on_the_device() {
    let (finish, wait) = mpsc::channel();
    let camera = Camera::start_with(move |_, ready| {
        let feed = Feed {
            raw: NativeVideoSource::new(
                VideoResolution {
                    width: 320,
                    height: 240,
                },
                false,
            ),
            #[cfg(all(feature = "nvenc", target_arch = "x86_64"))]
            hardware: None,
        };
        assert!(ready.send(Ok(feed)).is_ok());
        let _ = wait.recv();
    })
    .await
    .unwrap();
    assert!(!camera.finished());
    finish.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !camera.finished() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}
