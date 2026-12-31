// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Copy or paste an image on explicit request. The serialized draft has the same
//! file identity and size checks as a file selected through the native picker.
use crate::{Result, draft, files};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Cursor, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const LIMIT: u64 = 12 * 1024 * 1024;
const INVALID: &str = "Paste a PNG or JPEG image up to 12 MiB, or use + to attach a file.";
const FAILED: &str = "Could not prepare the pasted image. Use + to attach it.";
const LARGE: &str = "Pasted images must be under 12 MiB. Use + to attach the original file.";

/// X11 serves a selection from its owner on each paste. Keep this in the
/// running reader, not the short-lived command that requested the copy.
pub struct ImageSelection {
    _owner: x11_clipboard::Clipboard,
}

pub fn copy_png(bytes: Vec<u8>) -> Result<ImageSelection> {
    const COPY: &str = "Could not copy the image. Check the desktop clipboard.";
    if std::env::var_os("DISPLAY").is_none() {
        return Err("Copying images needs X11 or XWayland.");
    }
    if bytes.len() > LIMIT as usize || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(COPY);
    }
    let owner = x11_clipboard::Clipboard::new().map_err(|_| COPY)?;
    let png = owner.setter.get_atom("image/png").map_err(|_| COPY)?;
    owner
        .store(owner.setter.atoms.clipboard, png, bytes)
        .map_err(|_| COPY)?;
    Ok(ImageSelection { _owner: owner })
}

// Read only the explicit desktop clipboard on X11 or XWayland, never the
// primary selection, text, a file URI or a terminal's clipboard.
fn clipboard_image() -> Result<Vec<u8>> {
    if std::env::var_os("DISPLAY").is_none() {
        return Err("Pasting images needs X11 or XWayland. Use + to attach the image.");
    }
    let clip = x11_clipboard::Clipboard::new().map_err(|_| FAILED)?;
    let atoms = &clip.getter.atoms;
    let mut error = INVALID;
    for mime in ["image/png", "image/jpeg"] {
        let target = clip.getter.get_atom(mime).map_err(|_| FAILED)?;
        if let Ok(bytes) = clip.load(
            atoms.clipboard,
            target,
            atoms.property,
            Duration::from_secs(3),
        ) && !bytes.is_empty()
        {
            if bytes.len() > LIMIT as usize {
                error = LARGE;
                continue;
            }
            return Ok(bytes);
        }
    }
    Err(error)
}

fn image(data: &[u8]) -> Result<image::DynamicImage> {
    if data.is_empty() || data.len() > LIMIT as usize {
        return Err(INVALID);
    }
    let format = image::guess_format(data).map_err(|_| INVALID)?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg) {
        return Err(INVALID);
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| INVALID)
}

fn preview_path(id: Uuid) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let base = exe.parent()?;
    (base.file_name()? == "private-room").then(|| base.join(format!("paste-{id}.png")))
}

fn remove(root: &Path, id: Uuid) {
    let dir = root.join(format!("paste-{id}"));
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        let _ = fs::remove_file(dir.join("Clipboard.png"));
        let _ = fs::remove_file(dir.join("Clipboard.jpg"));
        let _ = fs::remove_dir(dir);
    }
    if let Some(path) = preview_path(id) {
        let _ = fs::remove_file(path);
    }
}

pub fn discard(token: Option<&str>) -> Result<Value> {
    let id = Uuid::parse_str(token.ok_or(FAILED)?).map_err(|_| FAILED)?;
    remove(&draft::runtime()?, id);
    Ok(json!({}))
}

fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| FAILED)?;
    f.write_all(data).map_err(|_| FAILED)
}

// Strip metadata. Prefer lossless PNG and keep transparency. A decoded
// photograph can greatly exceed the size of the JPEG on the clipboard.
fn encode(pic: &image::DynamicImage, limit: u64) -> Result<(&'static str, Vec<u8>)> {
    let mut buffer = Cursor::new(Vec::new());
    pic.write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|_| FAILED)?;
    if buffer.position() <= limit {
        return Ok(("Clipboard.png", buffer.into_inner()));
    }
    drop(buffer);
    use image::GenericImageView;
    if pic.color().has_alpha() && pic.pixels().any(|(_, _, p)| p[3] != 255) {
        return Err(LARGE);
    }
    let rgb = pic.to_rgb8();
    for quality in [90, 75] {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(&rgb)
            .map_err(|_| FAILED)?;
        if bytes.len() as u64 <= limit {
            return Ok(("Clipboard.jpg", bytes));
        }
    }
    Err(LARGE)
}

fn stage(root: &Path, data: &[u8]) -> Result<Value> {
    let pic = image(data)?;
    let (name, bytes) = encode(&pic, LIMIT)?;
    let id = Uuid::new_v4();
    let dir = root.join(format!("paste-{id}"));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|_| FAILED)?;
    let result = (|| {
        let path = dir.join(name);
        write_new(&path, &bytes)?;
        let selection = files::describe(&path, &fs::symlink_metadata(&path).map_err(|_| FAILED)?)?;
        let mut value = json!({"id":id,"file":selection});
        if let Some(path) = preview_path(id) {
            let thumb = pic.thumbnail(104, 68);
            let mut buf = Cursor::new(Vec::new());
            thumb
                .write_to(&mut buf, image::ImageFormat::Png)
                .map_err(|_| FAILED)?;
            write_new(&path, buf.get_ref())?;
            value["preview"] = json!({"w":thumb.width(),"h":thumb.height()});
        }
        Ok(value)
    })();
    if result.is_err() {
        remove(root, id);
    }
    result
}

pub fn paste() -> Result<Value> {
    let data = clipboard_image()?;
    let root = draft::runtime()?;
    expire(&root);
    stage(&root, &data)
}

pub fn expire(root: &Path) {
    let mut dirs = vec![root.to_owned()];
    if let Some(p) = preview_path(Uuid::nil()).and_then(|p| p.parent().map(Path::to_owned)) {
        dirs.push(p);
    }
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for item in entries.flatten() {
            let path = item.path();
            if let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("paste-"))
                .and_then(|s| Uuid::parse_str(s).ok())
                && item
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 86400)
            {
                remove(root, id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_fallback_keeps_the_dimensions_and_respects_the_cap() -> Result<()> {
        let mut pixels = image::RgbaImage::from_fn(128, 128, |x, y| {
            image::Rgba([x as u8, y as u8, (x * y) as u8, 255])
        });
        let pic = image::DynamicImage::ImageRgba8(pixels.clone());
        let (name, bytes) = encode(&pic, 16_384)?;
        assert_eq!(name, "Clipboard.jpg");
        assert!(bytes.len() <= 16_384);
        assert_eq!(image(&bytes)?.width(), 128);
        pixels.get_pixel_mut(0, 0)[3] = 0;
        assert_eq!(
            encode(&image::DynamicImage::ImageRgba8(pixels), 16_384),
            Err(LARGE)
        );
        Ok(())
    }
    #[test]
    #[ignore = "needs a private Xvfb display and replaces its clipboard"]
    fn copied_image_can_be_pasted_until_replaced() -> Result<()> {
        assert!(std::env::var("XAUTHORITY").is_ok_and(|path| path.contains("/xvfb-run.")));
        let img = image::RgbaImage::from_fn(512, 256, |x, y| {
            image::Rgba([x as u8, y as u8, (x * y) as u8, 150])
        });
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|_| FAILED)?;
        let original = bytes.into_inner();
        let _owner = copy_png(original.clone())?;
        assert_eq!(clipboard_image()?, original);
        assert!(copy_png(b"file:///tmp/photo.png".to_vec()).is_err());
        assert!(copy_png(vec![0; LIMIT as usize + 1]).is_err());
        assert_eq!(clipboard_image()?, original);
        Ok(())
    }

    #[test]
    fn paste_stages_a_private_image_that_can_be_discarded() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root).map_err(|_| FAILED)?;
        assert!(stage(&root, b"file:///tmp/photo.png").is_err());
        assert!(stage(&root, b"\x89PNG\r\n\x1a\nbad").is_err());
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(3, 2)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|_| FAILED)?;
        let item = stage(&root, bytes.get_ref())?;
        let (name, content) = files::read(&item["file"])?;
        assert_eq!(name, "Clipboard.png");
        assert_eq!(image(&content)?.width(), 3);
        let id = Uuid::parse_str(item["id"].as_str().ok_or(FAILED)?).map_err(|_| FAILED)?;
        remove(&root, id);
        assert!(files::read(&item["file"]).is_err());
        fs::remove_dir(root).map_err(|_| FAILED)
    }
}
