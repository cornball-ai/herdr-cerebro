// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pull the current remote picture and a small outgoing camera preview.
//! Keep encoding off the call controls socket. A slow reader skips frames.
use crate::{IO, Result, app_home, service::worker_dir};
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::PathBuf;
use std::{collections::VecDeque, fs, path::Path, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};
use twayblade_core::calls::{CallState, CallVideoTrack, Participant, VideoSource};
use twayblade_media::{LatestFrame, VideoFrame, VideoTracks};
use uuid::Uuid;

type Feeds = [Option<LatestFrame>; 2];

fn visible(track: &CallVideoTrack, members: &[Participant], camera: bool) -> bool {
    if track.local && (!camera || track.source != VideoSource::Camera) {
        return false;
    }
    members.iter().any(|m| {
        m.user_id == track.user_id
            && m.device_id == track.device_id
            && !m.media_blocked
            && match track.source {
                VideoSource::Screen => m.screen,
                VideoSource::Camera => m.video == Some(true),
            }
    })
}

fn same(a: &Feeds, b: &Feeds) -> bool {
    a.iter().zip(b).all(|(x, y)| match (x, y) {
        (None, None) => true,
        (Some(x), Some(y)) => x.same(y),
        _ => false,
    })
}

pub struct Preview {
    id: Uuid,
    feeds: Feeds,
    demand: mpsc::Sender<()>,
    latest: watch::Receiver<Value>,
}

impl Preview {
    pub fn key(&self) -> Uuid {
        self.id
    }

    pub fn update(out: &watch::Sender<Option<Self>>, state: &CallState, video: &VideoTracks) {
        let mut feeds = [None, None];
        for local in [false, true] {
            let selected = state
                .video_tracks
                .iter()
                .filter(|t| t.local == local && visible(t, &state.participants, state.local.video))
                .filter_map(|t| Some((t, video.get(&t.id)?)))
                .min_by_key(|(t, _)| (t.source != VideoSource::Screen, &t.id));
            feeds[usize::from(local)] = selected.map(|(_, slot)| slot);
        }
        if out
            .borrow()
            .as_ref()
            .is_some_and(|p| same(&p.feeds, &feeds))
        {
            return;
        }
        out.send_replace(
            feeds
                .iter()
                .any(Option::is_some)
                .then(|| Self::start(feeds)),
        );
    }

    fn start(feeds: Feeds) -> Self {
        let (demand, requests) = mpsc::channel(1);
        let (frames, latest) = watch::channel(Value::Null);
        tokio::spawn(serve(feeds.clone(), requests, frames));
        Self {
            id: Uuid::new_v4(),
            feeds,
            demand,
            latest,
        }
    }

    pub fn poll(&self) -> Value {
        if self.demand.is_closed() {
            return Value::Null;
        }
        let _ = self.demand.try_send(());
        self.latest.borrow().clone()
    }
}

async fn serve(feeds: Feeds, mut requests: mpsc::Receiver<()>, output: watch::Sender<Value>) {
    let mut views = [View::default(), View::default()];
    while requests.recv().await.is_some() {
        loop {
            if output.is_closed() {
                return;
            }
            let sources = feeds.clone();
            let rendered = tokio::task::spawn_blocking(move || {
                let mut reply = json!({});
                for (i, (name, size)) in [("remote", 512), ("local", 160)].iter().enumerate() {
                    let frame = sources[i].as_ref().and_then(LatestFrame::latest);
                    reply[*name] = views[i].render(frame, *size).unwrap_or(Value::Null);
                }
                (views, reply)
            })
            .await;
            let Ok((next, reply)) = rendered else { return };
            views = next;
            output.send_replace(reply);
            // Release all pictures if the pane goes away or the app stalls.
            match tokio::time::timeout(Duration::from_secs(2), requests.recv()).await {
                Ok(Some(())) => {}
                Ok(None) => return,
                Err(_) => {
                    views = [View::default(), View::default()];
                    output.send_replace(Value::Null);
                    break;
                }
            }
        }
    }
}

#[derive(Default)]
struct View {
    source: std::sync::Weak<VideoFrame>,
    pictures: VecDeque<Picture>,
}

impl View {
    fn render(&mut self, frame: Option<Arc<VideoFrame>>, size: u32) -> Result<Value> {
        let Some(frame) = frame else {
            *self = Self::default();
            return Ok(Value::Null);
        };
        let source = Arc::downgrade(&frame);
        if !self.source.ptr_eq(&source) {
            let picture = Picture::create(
                &worker_dir()?,
                &app_home()?.join("private-room"),
                &frame,
                size,
            )?;
            self.pictures.push_front(picture);
            // Herdr loads asynchronously. Keep two predecessors while it reads.
            self.pictures.truncate(3);
            self.source = source;
        }
        Ok(self.pictures.front().ok_or(IO)?.info.clone())
    }
}

struct Picture {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(unix)]
    link: PathBuf,
    #[cfg(windows)]
    _temporary: fs::File,
    info: Value,
}

#[cfg(unix)]
impl Drop for Picture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.link);
        let _ = fs::remove_file(&self.path);
    }
}

impl Picture {
    #[cfg(windows)]
    fn create(_runtime: &Path, profile: &Path, frame: &VideoFrame, size: u32) -> Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        // A normal Windows account may not create symlinks. Keep the only
        // copy in the private profile and let the OS delete it on exit.
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        const TEMPORARY: u32 = 0x100;
        let image = thumbnail(frame, size)?;
        let name = format!("call-{}.jpg", Uuid::new_v4());
        let mut file = fs::File::options()
            .create_new(true)
            .write(true)
            .attributes(TEMPORARY)
            .custom_flags(DELETE_ON_CLOSE)
            .open(profile.join(&name))
            .map_err(|_| IO)?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 78)
            .encode_image(&image)
            .map_err(|_| IO)?;
        Ok(Self {
            _temporary: file,
            info: json!({"file":name,"width":image.width(),"height":image.height()}),
        })
    }

    #[cfg(unix)]
    fn create(runtime: &Path, profile: &Path, frame: &VideoFrame, size: u32) -> Result<Self> {
        use std::os::unix::fs::{OpenOptionsExt, symlink};
        let image = thumbnail(frame, size)?;
        let name = format!("call-{}.jpg", Uuid::new_v4());
        let path = runtime.join(&name);
        let link = profile.join(&name);
        let mut options = fs::File::options();
        options.mode(0o600);
        let mut file = options
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|_| IO)?;
        // Only a disposable link goes into the profile. Don't link until the
        // runtime file is complete, and never replace an existing entry.
        let saved =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 78).encode_image(&image);
        if saved.is_err() || symlink(&path, &link).is_err() {
            let _ = fs::remove_file(path);
            return Err(IO);
        }
        Ok(Self {
            path,
            link,
            info: json!({"file":name,"width":image.width(),"height":image.height()}),
        })
    }
}

// A crash can interrupt Drop. Only the successor holding worker.lock
// cleans these links. Never follow a link to decide what to remove.
pub fn cleanup(runtime: &Path, profile: &Path) {
    for dir in [runtime, profile] {
        if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name
                .strip_prefix("call-")
                .and_then(|s| s.strip_suffix(".jpg"))
            else {
                continue;
            };
            if !Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
                continue;
            }
            let path = entry.path();
            #[cfg(unix)]
            let stale = (dir == runtime && entry.file_type().is_ok_and(|kind| kind.is_file()))
                || (dir == profile && fs::read_link(&path).is_ok_and(|p| p == runtime.join(name)));
            #[cfg(windows)]
            let stale = cerebro_core::windows::open_regular(&path).is_ok();
            if stale {
                let _ = fs::remove_file(path);
            }
        }
    }
}

// VideoFrame::new checks geometry. Sample directly from BGRA to avoid a
// second full-size allocation and rotate only the bounded result.
fn thumbnail(frame: &VideoFrame, size: u32) -> Result<image::RgbImage> {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 || w > 3840 || h > 2160 || frame.bgra.len() != (w * h * 4) as usize {
        return Err(IO);
    }
    let max = w.max(h);
    let width = (w * size.min(max) / max).max(1);
    let height = (h * size.min(max) / max).max(1);
    let pixels = image::RgbImage::from_fn(width, height, |x, y| {
        let offset = (((y * h / height) * w + x * w / width) * 4) as usize;
        let p = &frame.bgra[offset..offset + 3];
        image::Rgb([p[2], p[1], p[0]])
    });
    Ok(match frame.rotation {
        0 => pixels,
        90 => image::imageops::rotate90(&pixels),
        180 => image::imageops::rotate180(&pixels),
        270 => image::imageops::rotate270(&pixels),
        _ => return Err(IO),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn frame(rotation: u16) -> Result<VideoFrame> {
        VideoFrame::new(2, 1, rotation, 0, vec![1, 2, 3, 255, 4, 5, 6, 255]).map_err(|_| IO)
    }

    #[test]
    fn requires_a_matching_unblocked_device_and_visible_source() {
        let mut track = CallVideoTrack {
            id: "track".into(),
            user_id: "@lee:example.org".into(),
            device_id: "a".into(),
            local: false,
            source: VideoSource::Camera,
        };
        let mut members = [Participant {
            user_id: track.user_id.clone(),
            device_id: "a".into(),
            id: "member".into(),
            speaking: None,
            playback: Default::default(),
            connection_quality: None,
            display_name: None,
            muted: None,
            video: Some(true),
            media_blocked: false,
            screen: false,
        }];
        assert!(visible(&track, &members, false));
        track.local = true;
        assert!(!visible(&track, &members, false));
        assert!(visible(&track, &members, true));
        track.local = false;
        members[0].media_blocked = true;
        assert!(!visible(&track, &members, true));
        members[0].media_blocked = false;
        for state in [None, Some(false)] {
            members[0].video = state;
            assert!(!visible(&track, &members, true));
        }
        track.source = VideoSource::Screen;
        assert!(!visible(&track, &members, true));
        members[0].screen = true;
        assert!(visible(&track, &members, true));
        members[0].device_id = "b".into();
        assert!(!visible(&track, &members, true));
    }

    #[test]
    fn samples_bgra_and_rotates_after_downscaling() -> Result<()> {
        for (angle, size, first) in [
            (0, (2, 1), [3, 2, 1]),
            (90, (1, 2), [3, 2, 1]),
            (180, (2, 1), [6, 5, 4]),
            (270, (1, 2), [6, 5, 4]),
        ] {
            let img = thumbnail(&frame(angle)?, 512)?;
            assert_eq!(img.dimensions(), size);
            assert_eq!(img.get_pixel(0, 0).0, first);
        }
        let video = VideoFrame::new(1280, 720, 90, 0, vec![0; 1280 * 720 * 4]).map_err(|_| IO)?;
        assert_eq!(thumbnail(&video, 512)?.dimensions(), (288, 512));
        assert_eq!(thumbnail(&video, 160)?.dimensions(), (90, 160));
        let mut bad = frame(0)?;
        bad.bgra.clear();
        assert!(thumbnail(&bad, 512).is_err());
        Ok(())
    }

    #[test]
    fn replacing_track_even_under_same_id_requires_fresh_ticket() -> Result<()> {
        let a = LatestFrame::fixed(frame(0)?);
        let b = LatestFrame::fixed(frame(0)?);
        let prev = [Some(a.clone()), None];
        assert!(same(&prev, &[Some(a), None]));
        assert!(!same(&prev, &[Some(b), None]));
        assert!(!same(&prev, &[None, None]));
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn preview_lifetime() -> Result<()> {
        // Set the desktop directories only in an isolated child test process.
        if let Some(home) = std::env::var_os("CEREBRO_PREVIEW_TEST_HOME") {
            return check_feeds(Path::new(&home)).await;
        }
        let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::ensure(&home)?;
        let status = std::process::Command::new(std::env::current_exe().map_err(|_| IO)?)
            .env_clear()
            .env("HOME", &home)
            .env("TMPDIR", &home)
            .env("XDG_RUNTIME_DIR", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("CEREBRO_PREVIEW_TEST_HOME", &home)
            .args([
                "--exact",
                "call_video::tests::preview_lifetime",
                "--nocapture",
            ])
            .output()
            .map_err(|_| IO)?;
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        assert!(home.join("success").exists());
        fs::remove_dir_all(home).map_err(|_| IO)
    }

    #[cfg(unix)]
    async fn check_feeds(home: &Path) -> Result<()> {
        let profile = app_home()?.join("private-room");
        let runtime = worker_dir()?;
        assert!(profile.starts_with(home) && runtime.starts_with(home));
        crate::ensure(&profile)?;
        let mut preview = Preview::start([
            Some(LatestFrame::fixed(frame(90)?)),
            Some(LatestFrame::fixed(frame(0)?)),
        ]);
        assert!(fs::read_dir(&profile).map_err(|_| IO)?.next().is_none());
        assert_eq!(preview.poll(), Value::Null);
        let wait = Duration::from_secs(5);
        tokio::time::timeout(wait, preview.latest.changed())
            .await
            .map_err(|_| IO)?
            .map_err(|_| IO)?;
        let both = preview.latest.borrow().clone();
        let remote = profile.join(both["remote"]["file"].as_str().ok_or(IO)?);
        let local = profile.join(both["local"]["file"].as_str().ok_or(IO)?);
        assert_eq!(image::image_dimensions(&remote).map_err(|_| IO)?, (1, 2));
        assert_eq!(image::image_dimensions(&local).map_err(|_| IO)?, (2, 1));
        assert_eq!(preview.poll(), both);
        tokio::time::timeout(wait, preview.latest.changed())
            .await
            .map_err(|_| IO)?
            .map_err(|_| IO)?;
        assert_eq!(*preview.latest.borrow(), both);
        tokio::time::timeout(wait, preview.latest.changed())
            .await
            .map_err(|_| IO)?
            .map_err(|_| IO)?;
        assert!(preview.latest.borrow().is_null());
        assert!(!local.is_symlink() && !remote.is_symlink());
        assert!(fs::read_dir(runtime).map_err(|_| IO)?.next().is_none());
        fs::write(home.join("success"), []).map_err(|_| IO)
    }

    #[cfg(windows)]
    #[test]
    fn preview_is_readable_and_disappears_on_close_without_symlinks() -> Result<()> {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::ensure(&dir)?;
        let picture = Picture::create(&dir, &dir, &frame(90)?, 512)?;
        let file = dir.join(picture.info["file"].as_str().ok_or(IO)?);
        assert!(!file.is_symlink());
        assert_eq!(image::image_dimensions(&file).map_err(|_| IO)?, (1, 2));
        drop(picture);
        assert!(!file.exists());
        let runtime = dir.join("runtime");
        crate::ensure(&runtime)?;
        fs::write(&file, b"interrupted").map_err(|_| IO)?;
        let other = dir.join("call-portrait.jpg");
        fs::write(&other, b"keep").map_err(|_| IO)?;
        cleanup(&runtime, &dir);
        assert!(!file.exists());
        assert!(other.is_file());
        fs::remove_dir_all(dir).map_err(|_| IO)
    }

    #[cfg(unix)]
    #[test]
    fn only_links_enter_profile_and_crash_cleanup_preserves_unrelated_files() -> Result<()> {
        let runtime = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let profile = runtime.join("profile");
        crate::ensure(&profile)?;
        let picture = Picture::create(&runtime, &profile, &frame(90)?, 512)?;
        assert!(picture.link.is_symlink());
        assert_eq!(
            image::image_dimensions(&picture.link).map_err(|_| IO)?,
            (1, 2)
        );
        assert_eq!(
            fs::metadata(&picture.path)
                .map_err(|_| IO)?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let (link, path) = (picture.link.clone(), picture.path.clone());
        drop(picture);
        assert!(!link.is_symlink() && !path.exists());
        assert!(Picture::create(&runtime, &profile.join("missing"), &frame(0)?, 512).is_err());
        assert_eq!(fs::read_dir(&runtime).map_err(|_| IO)?.count(), 1);
        let picture = Picture::create(&runtime, &profile, &frame(90)?, 512)?;
        let unrelated = runtime.join("call-family.jpg");
        fs::write(&unrelated, b"keep").map_err(|_| IO)?;
        symlink(&unrelated, &link).map_err(|_| IO)?;
        let regular = profile.join(format!("call-{}.jpg", Uuid::new_v4()));
        fs::write(&regular, b"keep").map_err(|_| IO)?;
        cleanup(&runtime, &profile);
        assert!(!picture.link.is_symlink() && !picture.path.exists());
        assert!(link.is_symlink() && unrelated.exists() && regular.exists());
        drop(picture);
        fs::remove_dir_all(runtime).map_err(|_| IO)
    }
}
