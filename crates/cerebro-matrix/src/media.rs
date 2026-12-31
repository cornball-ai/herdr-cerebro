// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Resolve attachments inside the Matrix worker. The panel gets an opaque
//! handle and bounded display images. It never receives decryption keys.
#[cfg(target_os = "linux")]
use crate::player::Player;
use crate::{IO, Result, ensure, write};
use matrix_sdk::{
    Client, Room,
    reqwest::{self, Url},
    ruma::{OwnedMxcUri, events::room::MediaSource},
};
use matrix_sdk_crypto::AttachmentDecryptor;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{task::JoinHandle, time::timeout};
use uuid::Uuid;
const FAILED: &str = "Could not load this attachment.";
const STALE: &str = "Refresh the room and try again.";
const MAX: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 12 * 1024 * 1024;
static PREVIEWS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

fn animation(content: &Value) -> bool {
    let info = &content["info"];
    let mime = info["mimetype"]
        .as_str()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let name = content["filename"]
        .as_str()
        .or_else(|| content["body"].as_str())
        .unwrap_or_default();
    match content["msgtype"].as_str() {
        Some("m.image" | "m.file")
            if mime.eq_ignore_ascii_case("image/gif")
                || ((mime.is_empty() || mime == "application/octet-stream")
                    && name
                        .rsplit_once('.')
                        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("gif"))) =>
        {
            true
        }
        Some("m.file" | "m.video") => {
            info["fi.mau.gif"] == true
                || (info["fi.mau.loop"] == true
                    && info["fi.mau.autoplay"] == true
                    && info["fi.mau.no_audio"] == true
                    && info["fi.mau.hide_controls"] == true)
        }
        _ => false,
    }
}

fn link(text: &str) -> Option<Url> {
    text.split([' ', '\n', '\t', '<', '>', '"', '\r'])
        .filter(|s| s.len() <= 2048)
        .filter_map(|token| {
            let raw = token.split_once("](").map_or(token, |(_, u)| u);
            let mut raw = raw
                .trim_start_matches(['(', '['])
                .trim_end_matches(['.', ',', ';', '!', '?']);
            // Only remove closing punctuation that is outside the URL.
            for (left, right) in [('(', ')'), ('[', ']')] {
                let extra = raw
                    .matches(right)
                    .count()
                    .saturating_sub(raw.matches(left).count());
                for _ in 0..extra {
                    let Some(trimmed) = raw.strip_suffix(right) else {
                        break;
                    };
                    raw = trimmed;
                }
            }
            Url::parse(raw).ok()
        })
        .find(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
        })
}

// A preview supplied with the message needs no URL disclosure. Never trust
// the card's own target or a remote image URL. The body owns the destination.
fn embedded(content: &Value, url: &Url) -> Option<(Value, Option<MediaSource>)> {
    for field in [
        "com.beeper.linkpreviews",
        "m.link_previews",
        "m.linkpreviews",
        "org.matrix.msc4095.link_previews",
    ] {
        for data in content[field].as_array().into_iter().flatten().take(6) {
            let matched = data["matched_url"]
                .as_str()
                .or_else(|| data["matrix:matched_url"].as_str())
                .or_else(|| data["url"].as_str())
                .or_else(|| data["og:url"].as_str());
            if matched.and_then(|s| Url::parse(s).ok()).as_ref() != Some(url) {
                continue;
            }
            let encrypted = [
                "beeper:image:encryption",
                "matrix:image:encryption",
                "og:image:encrypted",
            ]
            .iter()
            .find_map(|k| {
                let info = data.get(*k)?;
                let uri = OwnedMxcUri::from(info["url"].as_str()?);
                if !uri.is_valid() {
                    return None;
                }
                serde_json::from_value(info.clone())
                    .ok()
                    .map(MediaSource::Encrypted)
            });
            let fields = data
                .get("preview")
                .filter(|v| v.is_object())
                .unwrap_or(data);
            if let Ok((value, uri)) = card(&fields.to_string()) {
                return Some((value, encrypted.or_else(|| uri.map(MediaSource::Plain))));
            }
            if encrypted.is_some() {
                return Some((json!({}), encrypted));
            }
        }
    }
    None
}

fn automatic(url: &Url) -> bool {
    let Some(domain) = url.domain() else {
        return false;
    };
    let domain = domain.trim_end_matches('.');
    url.scheme() == "https"
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && domain.contains('.')
        && ![
            ".local",
            ".localhost",
            ".internal",
            ".home.arpa",
            ".onion",
            ".lan",
            ".test",
            ".localdomain",
            ".ts.net",
            ".home",
            ".corp",
            ".invalid",
        ]
        .iter()
        .any(|s| domain.ends_with(s))
        && !url.path().split('/').any(|s| {
            s.len() > 40
                || s.contains(['%', '=', ';', '@'])
                || [
                    "login",
                    "token",
                    "auth",
                    "invite",
                    "reset",
                    "oauth",
                    "verify",
                    "password",
                    "join_group",
                    "join",
                    "sign-in",
                    "signup",
                    "signin",
                    "invitation",
                    "unsubscribe",
                    "recover",
                    "access",
                    "sso",
                ]
                .contains(&s.to_ascii_lowercase().as_str())
        })
}

fn local_title(url: &Url) -> String {
    let label = url
        .path_segments()
        .and_then(|mut s| s.rfind(|v| !v.is_empty()))
        .unwrap_or_default()
        .replace("%20", " ")
        .replace(['-', '_'], " ");
    if label.len() > 80 || label.is_empty() || label.contains('%') {
        return url.host_str().unwrap_or_default().to_owned();
    }
    label
}

// Bridges sometimes send a generic m.file even for voice messages.
fn file_kind(content: &Value) -> &'static str {
    let mime = content["info"]["mimetype"]
        .as_str()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "audio/mpeg" | "audio/mp3" | "audio/mp4" | "audio/x-m4a" | "audio/flac" | "audio/wav"
        | "audio/x-wav" | "audio/ogg" | "audio/opus" | "audio/webm" => "audio",
        "video/mp4" | "video/webm" => "video",
        m if m.starts_with("image/") => "image",
        "" | "application/octet-stream" => {
            let name = content["filename"]
                .as_str()
                .or_else(|| content["body"].as_str())
                .unwrap_or_default();
            match name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .as_deref()
            {
                Some("ogg" | "opus" | "wav" | "flac" | "m4a" | "mp3") => "audio",
                Some("mp4" | "webm") => "video",
                _ => "file",
            }
        }
        _ => "file",
    }
}

fn download_name(content: &Value, kind: &str) -> Option<String> {
    if kind == "animation" {
        // Matrix uses body as a caption when a separate filename is set.
        let name = content["filename"]
            .as_str()
            .or_else(|| content["body"].as_str())?;
        return (name.len() <= 255
            && name.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(ext.to_ascii_lowercase().as_str(), "gif" | "mp4" | "webm")
            }))
        .then(|| name.to_owned());
    }
    if !matches!(kind, "file" | "audio") {
        return None;
    }
    let raw = content["filename"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| content["body"].as_str())
        .unwrap_or("Attachment");
    let mime = content["info"]["mimetype"].as_str().unwrap_or_default();
    let name = crate::download::name(raw, kind == "file" && mime == "application/pdf");
    if kind == "file" {
        return Some(name);
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if matches!(
        extension.as_deref(),
        Some("ogg" | "opus" | "wav" | "flac" | "m4a" | "mp3" | "webm")
    ) {
        return Some(name);
    }
    // A voice note may have a caption or an unrelated file type as its name.
    let suffix = match mime {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/flac" => "flac",
        "audio/webm" => "webm",
        _ => "audio",
    };
    Some(format!("Recording.{suffix}"))
}

// Matrix reports milliseconds. Voice notes can include up to 1024 units
// of amplitude per sample. Keep one peak per bucket for the desktop track.
fn audio_info(content: &Value) -> Value {
    let ext = &content["org.matrix.msc1767.audio"];
    let audio = &content["m.audio"];
    let info = &content["info"];
    let fields = [ext, audio, info];
    let duration = fields.iter().find_map(|v| {
        v["duration"]
            .as_u64()
            .filter(|ms| (1..=604_800_000).contains(ms))
    });
    let mut waveform = Vec::new();
    if let Some(points) = fields.iter().find_map(|v| {
        v["waveform"]
            .as_array()
            .filter(|w| !w.is_empty() && w.len() <= 4096)
    }) {
        let count = points.len().min(64);
        for i in 0..count {
            let bucket = &points[i * points.len() / count..(i + 1) * points.len() / count];
            let peak = bucket.iter().filter_map(Value::as_u64).max().unwrap_or(0);
            waveform.push(peak.min(1024));
        }
    }
    json!({"duration":duration.map(|ms| ms as f64 / 1000.0), "waveform":waveform})
}

#[derive(Clone)]
pub struct Asset {
    kind: &'static str,
    #[cfg(target_os = "linux")]
    image_event: bool,
    thumbnail: Option<MediaSource>,
    source: Option<MediaSource>,
    url: Option<Url>,
    embedded: Option<Value>,
    audio: Option<Value>,
    size: u64,
    save_as: Option<String>,
}
impl Asset {
    pub fn is_link(&self) -> bool {
        self.kind == "link"
    }
    pub fn parse(content: &Value, item: &Value) -> Option<Self> {
        Self::parse_for(content, item, cfg!(target_os = "linux"))
    }

    fn parse_for(content: &Value, item: &Value, playback: bool) -> Option<Self> {
        if item["locked"] == true || item["tool"] == true {
            return None;
        }
        let kind = match content["msgtype"].as_str()? {
            _ if animation(content) => "animation",
            "m.image" => "image",
            "m.audio" => "audio",
            "m.video" => "video",
            "m.file" => file_kind(content),
            "m.text" | "m.notice" | "m.emote" => {
                let url = link(item["text"].as_str()?)?;
                let preview = item["edit"]
                    .is_null()
                    .then(|| embedded(content, &url))
                    .flatten();
                let (embedded, source) = preview
                    .map(|(text, pic)| (Some(text), pic))
                    .unwrap_or_default();
                return Some(Self {
                    kind: "link",
                    #[cfg(target_os = "linux")]
                    image_event: false,
                    thumbnail: None,
                    embedded,
                    audio: None,
                    source,
                    url: Some(url),
                    size: 0,
                    save_as: None,
                });
            }
            _ => return None,
        };
        // Until a native decoder has its own sandbox, offer an explicit
        // download. Never pass a media URL or the plaintext to a shell.
        let presented = match kind {
            "animation" if !playback && content["msgtype"] == "m.image" => "image",
            "animation" | "video" | "audio" if !playback => "file",
            _ => kind,
        };
        let source = serde_json::from_value(content.clone()).ok()?;
        let info = &content["info"];
        let thumbnail = if presented != "animation" {
            None
        } else if let Some(file) = info.get("thumbnail_file") {
            serde_json::from_value(file.clone())
                .ok()
                .map(MediaSource::Encrypted)
        } else if matches!(source, MediaSource::Plain(_)) {
            serde_json::from_value(info["thumbnail_url"].clone())
                .ok()
                .map(MediaSource::Plain)
        } else {
            None
        };
        Some(Self {
            kind: presented,
            #[cfg(target_os = "linux")]
            image_event: content["msgtype"] == "m.image",
            thumbnail,
            source: Some(source),
            url: None,
            embedded: None,
            audio: (presented == "audio").then(|| audio_info(content)),
            size: content["info"]["size"].as_u64().unwrap_or(0),
            save_as: download_name(content, if kind == "audio" { kind } else { presented }),
        })
    }
}

fn render(bytes: &[u8], path: &Path) -> Result<Value> {
    render_picture(bytes, path, false)
}

fn render_picture(bytes: &[u8], path: &Path, detail: bool) -> Result<Value> {
    if bytes.len() > MAX_IMAGE {
        return Err(FAILED);
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| FAILED)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut pic = reader.decode().map_err(|_| FAILED)?;
    if pic.color().bytes_per_pixel() > 4 {
        pic = image::DynamicImage::ImageRgba8(pic.into_rgba8());
    }
    let (w, h) = if detail { (4096, 4096) } else { (1080, 900) };
    let scaled = pic.width() > w || pic.height() > h;
    if scaled {
        pic = pic.thumbnail(w, h);
    }
    // Strip metadata and keep transparency. A JPEG can expand considerably
    // when written as PNG. Stay within the desktop paste limit.
    let (buf, width, height) = encode_display(pic, MAX_IMAGE)?;
    write(path, &buf, 0o600)?;
    Ok(
        json!({"file":path.file_name().and_then(|n|n.to_str()),"w":width,"h":height,
        "larger":scaled && !detail}),
    )
}

fn encode_display(mut pic: image::DynamicImage, limit: usize) -> Result<(Vec<u8>, u32, u32)> {
    loop {
        let mut buf = Cursor::new(Vec::new());
        pic.write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|_| FAILED)?;
        if buf.position() <= limit as u64 {
            return Ok((buf.into_inner(), pic.width(), pic.height()));
        }
        if pic.width() <= 1 && pic.height() <= 1 {
            return Err(TOO_LARGE);
        }
        pic = pic.thumbnail(pic.width().div_ceil(2), pic.height().div_ceil(2));
    }
}

const TOO_LARGE: &str = "Attachment exceeds the download limit.";

#[derive(Clone, Copy)]
enum Thumbnail {
    Preview,
    Avatar,
}

// Construct the URL on the signed-in homeserver. An mxc domain is a path
// component, never a request destination. Do not follow server redirects.
fn media_url(
    mut server: Url,
    uri: &OwnedMxcUri,
    thumb: Option<Thumbnail>,
    legacy: bool,
) -> Result<Url> {
    let (domain, id) = uri.parts().map_err(|_| FAILED)?;
    if server.scheme() != "https"
        || !server.username().is_empty()
        || server.password().is_some()
        || matches!(id, "." | "..")
    {
        return Err(FAILED);
    }
    server.set_query(None);
    server.set_fragment(None);
    {
        let mut path = server.path_segments_mut().map_err(|_| FAILED)?;
        path.pop_if_empty();
        if legacy {
            path.extend(["_matrix", "media", "v3"]);
        } else {
            path.extend(["_matrix", "client", "v1", "media"]);
        }
        path.extend([
            if thumb.is_some() {
                "thumbnail"
            } else {
                "download"
            },
            domain.as_str(),
            id,
        ]);
    }
    if let Some(kind) = thumb {
        let (width, height, method) = match kind {
            Thumbnail::Preview => ("480", "300", "scale"),
            Thumbnail::Avatar => ("80", "80", "crop"),
        };
        server
            .query_pairs_mut()
            .append_pair("width", width)
            .append_pair("height", height)
            .append_pair("method", method);
    }
    Ok(server)
}

fn append(data: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<()> {
    if chunk.len() > limit.saturating_sub(data.len()) {
        return Err(TOO_LARGE);
    }
    // Vec normally doubles its allocation. Clamp that growth to the cap
    // even when a response arrives in uneven chunks.
    let needed = data.len() + chunk.len();
    if needed > data.capacity() {
        let capacity = needed.max(data.capacity().saturating_mul(2)).min(limit);
        data.try_reserve_exact(capacity - data.len())
            .map_err(|_| FAILED)?;
    }
    data.extend_from_slice(chunk);
    Ok(())
}

async fn bytes(
    client: &Client,
    source: MediaSource,
    thumbnail: bool,
    limit: usize,
) -> Result<Vec<u8>> {
    // A slow automatic preview must not hold up Play. Keep large files
    // serialized to bound the memory needed to verify encrypted downloads.
    static IMAGES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    static FILES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let lane = if limit == MAX_IMAGE { &IMAGES } else { &FILES };
    let _permit = lane.acquire().await.map_err(|_| FAILED)?;
    bounded_bytes(
        client,
        source,
        thumbnail.then_some(Thumbnail::Preview),
        limit,
    )
    .await
}

// Rooms, bridges and members share the same wire limits. Only the
// re-encoded square PNG is cached. Avatar jobs have separate permits.
pub(super) async fn avatar_thumbnail(client: &Client, uri: OwnedMxcUri) -> Option<Vec<u8>> {
    timeout(
        Duration::from_secs(10),
        bounded_bytes(
            client,
            MediaSource::Plain(uri),
            Some(Thumbnail::Avatar),
            512 * 1024,
        ),
    )
    .await
    .ok()?
    .ok()
}

async fn bounded_bytes(
    client: &Client,
    source: MediaSource,
    thumbnail: Option<Thumbnail>,
    limit: usize,
) -> Result<Vec<u8>> {
    let http = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| FAILED)?;
    let token = client.access_token().ok_or(FAILED)?;
    let request = download(
        client.homeserver(),
        &token,
        |url| http.get(url),
        source,
        thumbnail,
        limit,
    );
    // The original request and a legacy retry share one deadline.
    timeout(Duration::from_secs(30), request)
        .await
        .map_err(|_| FAILED)?
}

async fn download(
    server: Url,
    token: &str,
    get: impl Fn(Url) -> reqwest::RequestBuilder,
    source: MediaSource,
    thumbnail: Option<Thumbnail>,
    limit: usize,
) -> Result<Vec<u8>> {
    // Only the original ciphertext matches an encrypted attachment's metadata.
    let (uri, thumb) = match &source {
        MediaSource::Plain(uri) => (uri, thumbnail),
        MediaSource::Encrypted(file) => (&file.url, None),
    };
    // Some bridge media has an original but no crop. Try that original
    // on the same authenticated endpoint before any legacy request. Keep
    // the same byte cap and deadline. Never retry a denial or redirect.
    let normal = [(false, thumb), (true, thumb)];
    let avatar = [(false, thumb), (false, None), (true, thumb), (true, None)];
    let attempts: &[_] = if matches!(thumb, Some(Thumbnail::Avatar)) {
        &avatar
    } else {
        &normal
    };
    for &(legacy, size) in attempts {
        let mut request = get(media_url(server.clone(), uri, size, legacy)?);
        if !legacy {
            request = request.bearer_auth(token);
        }
        let mut response = request.send().await.map_err(|_| FAILED)?;
        if matches!(response.status().as_u16(), 404 | 405 | 501) {
            continue;
        }
        if !response.status().is_success() {
            return Err(FAILED);
        }
        if response
            .content_length()
            .is_some_and(|len| len > limit as u64)
        {
            return Err(TOO_LARGE);
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
            append(&mut data, &chunk, limit)?;
        }
        let MediaSource::Encrypted(file) = source else {
            return Ok(data);
        };
        return tokio::task::spawn_blocking(move || {
            let mut input = data.as_slice();
            let mut reader =
                AttachmentDecryptor::new(&mut input, (*file).into()).map_err(|_| FAILED)?;
            // The SDK checks the digest at EOF. Never return a prefix or
            // stop reading at exactly the cap before that check runs.
            let mut clear = Vec::with_capacity(data.len());
            reader.read_to_end(&mut clear).map_err(|_| FAILED)?;
            Ok(clear)
        })
        .await
        .map_err(|_| FAILED)?;
    }
    Err(FAILED)
}

fn card(raw: &str) -> Result<(Value, Option<OwnedMxcUri>)> {
    let metadata: Value = serde_json::from_str(raw).map_err(|_| FAILED)?;
    let field = |keys: &[&str], n: usize| {
        keys.iter().find_map(|key| metadata[*key].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or_default()
            .split_whitespace().collect::<Vec<_>>().join(" ")
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}'))
            .take(n)
            .collect::<String>()
    };
    let title = field(&["og:title", "title", "twitter:title"], 200);
    let desc = field(
        &["og:description", "description", "twitter:description"],
        400,
    );
    let uri = ["og:image", "og:image:url", "image", "thumbnail_url"]
        .iter()
        .filter_map(|key| {
            metadata[*key]
                .as_str()
                .or_else(|| metadata[*key]["url"].as_str())
        })
        .map(OwnedMxcUri::from)
        .find(|u| u.is_valid());
    if title.is_empty() && desc.is_empty() && uri.is_none() {
        return Err("No link preview available.");
    }
    let mut value = json!({"title":title,"description":desc});
    let site = field(&["og:site_name", "site_name", "provider_name"], 80);
    if !site.is_empty() {
        value["site"] = site.into();
    }
    Ok((value, uri))
}

// The request may leave the viewport before the next UI poll. Release the
// decoder immediately and remove its JPEG if nobody claims the result.
struct Poster(PathBuf, Value);
impl Poster {
    // Use the same bounded still-image reader as Matrix photos. Only
    // thumbnails and m.image events are eligible, never a video payload.
    async fn image(data: Vec<u8>, dir: &Path) -> Result<Self> {
        let path = dir.join(format!("{}.png", Uuid::new_v4()));
        tokio::task::spawn_blocking(move || {
            let picture = render(&data, &path)?;
            let mut poster = Self(path, Value::Null);
            let ratio =
                picture["h"].as_f64().ok_or(FAILED)? / picture["w"].as_f64().ok_or(FAILED)?;
            poster.1 = json!({"frame":picture["file"],"ratio":ratio.clamp(0.15,2.5)});
            Ok(poster)
        })
        .await
        .map_err(|_| FAILED)?
    }

    #[cfg(target_os = "linux")]
    async fn decode(data: Vec<u8>, dir: &Path) -> Result<Self> {
        let mut player = Player::open(Uuid::new_v4(), data, cerebro_media::STILL, dir)?;
        player.first_frame().await?;
        Self::take(&mut player)
    }

    #[cfg(target_os = "linux")]
    fn take(player: &mut Player) -> Result<Self> {
        let (path, value) = player.take_picture().ok_or(FAILED)?;
        Ok(Self(path, value))
    }
}
impl Drop for Poster {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

enum Data {
    Card(Value),
    #[cfg(target_os = "linux")]
    Clip(Vec<u8>),
    Poster(Poster),
    Document(crate::download::Saved),
}
async fn fetch(
    client: Client,
    asset: Asset,
    path: PathBuf,
    save_audio: bool,
    poster: bool,
) -> Result<Data> {
    if let Some(url) = asset.url {
        // Embedded cards never use the URL preview endpoint, even on image failure.
        let (mut value, source) = if let Some(card) = asset.embedded {
            (card, asset.source)
        } else {
            let media = client.media();
            let raw = timeout(
                Duration::from_secs(15),
                media.get_media_preview(url.as_str(), None),
            )
            .await
            .map_err(|_| FAILED)?
            .ok()
            .flatten()
            .ok_or("This homeserver has no preview for the link.")?;
            let (value, uri) = card(raw.get())?;
            (value, uri.map(MediaSource::Plain))
        };
        if let Some(source) = source
            && let Ok(data) = bytes(&client, source, true, MAX_IMAGE).await
            && let Ok(Ok(pic)) = tokio::task::spawn_blocking(move || render(&data, &path)).await
        {
            value["picture"] = pic;
        }
        return Ok(Data::Card(value));
    }
    let small = asset.kind == "image" || poster;
    if asset.size > MAX as u64 || (small && asset.size > MAX_IMAGE as u64) {
        return Err("Images up to 12 MiB and other files up to 64 MiB are supported.");
    }
    let _permit = if poster {
        Some(PREVIEWS.acquire().await.map_err(|_| FAILED)?)
    } else {
        None
    };
    if poster
        && let Some(source) = asset.thumbnail
        && let Ok(data) = bytes(&client, source, false, MAX_IMAGE).await
        && let Ok(still) = Poster::image(data, path.parent().ok_or(IO)?).await
    {
        return Ok(Data::Poster(still));
    }
    let data = bytes(
        &client,
        asset.source.ok_or(FAILED)?,
        false,
        if small { MAX_IMAGE } else { MAX },
    )
    .await?;
    #[cfg(target_os = "linux")]
    if poster {
        let dir = path.parent().ok_or(IO)?;
        let fallback = asset.image_event.then(|| data.clone());
        return match (Poster::decode(data, dir).await, fallback) {
            (Err(error), Some(image)) => Poster::image(image, dir).await.map_err(|_| error),
            (result, _) => result,
        }
        .map(Data::Poster);
    }
    if asset.kind == "image" {
        let picture = tokio::task::spawn_blocking(move || render(&data, &path))
            .await
            .map_err(|_| FAILED)??;
        return Ok(Data::Card(json!({"picture":picture})));
    }
    if (asset.kind == "file" || save_audio)
        && let Some(name) = asset.save_as
    {
        let saved =
            tokio::task::spawn_blocking(move || crate::download::Saved::download(&name, &data))
                .await
                .map_err(|_| FAILED)??;
        return Ok(Data::Document(saved));
    }
    #[cfg(target_os = "linux")]
    return Ok(Data::Clip(data));
    #[cfg(not(target_os = "linux"))]
    Err(FAILED)
}

struct Entry {
    scope: Uuid,
    event: String,
    asset: Asset,
    job: Option<JoinHandle<Result<Data>>>,
    ready: Option<Value>,
    saved: Option<crate::download::Saved>,
    preview: PathBuf,
}
impl Entry {
    // A unique path prevents Herdr reusing the cached first frame on replay.
    fn retain_frame(&mut self, mut poster: Poster) -> Value {
        std::mem::swap(&mut self.preview, &mut poster.0);
        self.ready = Some(poster.1.clone());
        poster.1.take()
    }
}
impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(task) = self.job.take() {
            task.abort();
        }
        let _ = fs::remove_file(&self.preview);
    }
}

// Keep one high-resolution copy per account, only after an explicit
// viewer or copy request. The room timeline continues to use its thumbnail.
struct Detail {
    id: Uuid,
    state: DetailState,
}
enum DetailState {
    Loading(JoinHandle<Result<Poster>>),
    Ready(Poster),
}
impl Detail {
    fn start(id: Uuid, client: Client, source: MediaSource, dir: &Path) -> Self {
        let path = dir.join(format!("{}.png", Uuid::new_v4()));
        let job = tokio::spawn(async move {
            let _permit = PREVIEWS.acquire().await.map_err(|_| FAILED)?;
            let data = bytes(&client, source, false, MAX_IMAGE).await?;
            tokio::task::spawn_blocking(move || {
                let info = render_picture(&data, &path, true)?;
                Ok(Poster(path, info))
            })
            .await
            .map_err(|_| FAILED)?
        });
        Self {
            id,
            state: DetailState::Loading(job),
        }
    }

    async fn poll(&mut self) -> Result<Value> {
        if let DetailState::Loading(job) = &mut self.state {
            if !job.is_finished() {
                return Ok(json!({"loading":true}));
            }
            self.state = DetailState::Ready(job.await.map_err(|_| FAILED)??);
        }
        let DetailState::Ready(Poster(_, info)) = &self.state else {
            return Err(FAILED);
        };
        Ok(json!({"picture":info}))
    }
}
impl Drop for Detail {
    fn drop(&mut self) {
        if let DetailState::Loading(job) = &self.state {
            job.abort();
        }
    }
}

#[cfg(target_os = "linux")]
fn copy_picture(path: PathBuf) -> Result<crate::clipboard::ImageSelection> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(STALE);
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(|_| STALE)?
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| FAILED)?;
    crate::clipboard::copy_png(data)
}

#[derive(Default)]
pub struct Gallery {
    detail: Option<Detail>,
    #[cfg(target_os = "linux")]
    clipboard: Option<crate::clipboard::ImageSelection>,
    entries: HashMap<Uuid, Entry>,
    #[cfg(target_os = "linux")]
    player: Option<Player>,
    dir: PathBuf,
}
impl Gallery {
    // All devices share the preview directory. Clean it once at worker
    // startup, never when another account joins an existing reader.
    pub fn cleanup(root: &Path) -> Result<()> {
        let dir = root.join("previews");
        ensure(&dir)?;
        for file in fs::read_dir(&dir).map_err(|_| IO)?.flatten() {
            let path = file.path();
            if path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Uuid::parse_str(s).ok())
                .is_some()
                && matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("png" | "jpg")
                )
            {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
    pub fn new(root: &Path) -> Result<Self> {
        let dir = root.join("previews");
        ensure(&dir)?;
        Ok(Self {
            dir,
            ..Self::default()
        })
    }
    pub fn register(
        &mut self,
        scope: Uuid,
        items: &mut [Value],
        mut sources: HashMap<String, Asset>,
        public: bool,
    ) {
        if self.entries.len() > 1024 {
            self.entries.retain(|_, e| e.scope == scope);
        }
        let mut keep = std::collections::HashSet::new();
        for item in items {
            let Some(event) = item["event"].as_str() else {
                continue;
            };
            let Some(asset) = sources.remove(event) else {
                continue;
            };
            let identity = format!("{event}-{}", item["edit"]);
            let key = self
                .entries
                .iter()
                .find(|(_, e)| e.scope == scope && e.event == identity)
                .map(|(id, _)| *id)
                .unwrap_or_else(Uuid::new_v4);
            keep.insert(key);
            let thumbnail = asset.is_link() && matches!(asset.source, Some(MediaSource::Plain(_)));
            let fetch_url =
                public && asset.embedded.is_none() && asset.url.as_ref().is_some_and(automatic);
            item["asset"] = json!({
                "id":key,"kind":asset.kind,"auto":asset.kind=="image" || thumbnail || fetch_url ||
                    (asset.kind=="animation" && asset.size<=MAX_IMAGE as u64),
                "privateImage":asset.is_link() && matches!(asset.source,Some(MediaSource::Encrypted(_))),
                "name":asset.save_as,"bytes":asset.size,"audio":asset.audio,
                "card":asset.embedded,"label":asset.url.as_ref().map(local_title),
                "url":asset.url.as_ref().map(|u|u.as_str()),
                "site":asset.url.as_ref().and_then(|u|u.host_str())
            });
            // An eager temporary Entry unlinks the existing PNG on Drop.
            self.entries.entry(key).or_insert_with(|| Entry {
                scope,
                event: identity,
                asset,
                job: None,
                ready: None,
                saved: None,
                preview: self.dir.join(format!("{key}.png")),
            });
        }
        self.entries
            .retain(|id, e| e.scope != scope || keep.contains(id));
        if self
            .detail
            .as_ref()
            .is_some_and(|d| !self.entries.contains_key(&d.id))
        {
            self.detail = None;
        }
    }
    pub fn expire(&mut self) {
        #[cfg(target_os = "linux")]
        if self.player.as_ref().is_some_and(Player::expired) {
            self.player = None;
        }
    }
    async fn picture(
        &mut self,
        client: Client,
        scope: Uuid,
        id: Uuid,
        copy: bool,
    ) -> Result<Value> {
        let entry = self
            .entries
            .get(&id)
            .filter(|e| e.scope == scope && e.asset.kind == "image")
            .ok_or(STALE)?;
        let preview = entry
            .ready
            .as_ref()
            .and_then(|card| card.get("picture"))
            .ok_or(STALE)?;
        #[cfg(not(target_os = "linux"))]
        if copy {
            return Err("Image copying is unavailable on this desktop.");
        }
        #[cfg(target_os = "linux")]
        if copy {
            // Copy what's available now. A slow download must never overwrite
            // a more recent clipboard selection when it finally finishes.
            let (path, small) = match &self.detail {
                Some(Detail {
                    id: key,
                    state: DetailState::Ready(Poster(path, _)),
                }) if *key == id => (path.clone(), false),
                _ => (entry.preview.clone(), preview["larger"] == true),
            };
            self.clipboard = Some(
                tokio::task::spawn_blocking(move || copy_picture(path))
                    .await
                    .map_err(|_| FAILED)??,
            );
            return Ok(json!({"copied":true,"preview":small}));
        }
        if preview["larger"] != true {
            return Ok(json!({"picture":preview}));
        }
        if self.detail.as_ref().is_none_or(|d| d.id != id) {
            let source = entry.asset.source.clone().ok_or(FAILED)?;
            self.detail = Some(Detail::start(id, client, source, &self.dir));
        }
        let result = self.detail.as_mut().ok_or(FAILED)?.poll().await;
        if result.is_err() {
            self.detail = None;
        }
        result
    }

    pub async fn request(
        &mut self,
        room: Room,
        scope: Uuid,
        action: &str,
        token: &str,
    ) -> Result<Value> {
        let id = Uuid::parse_str(token).map_err(|_| STALE)?;
        if matches!(action, "view-image" | "copy-image") {
            return self
                .picture(room.client(), scope, id, action == "copy-image")
                .await;
        }
        let entry = self
            .entries
            .get_mut(&id)
            .filter(|e| e.scope == scope)
            .ok_or(STALE)?;
        let animation = entry.asset.kind == "animation";
        let play = action == "play-animation";
        if play && !animation {
            return Err(STALE);
        }
        if action == "stop-media" {
            #[cfg(target_os = "linux")]
            if self.player.as_ref().is_some_and(|p| p.id == id) {
                self.player = None;
            }
            if let Some(job) = entry.job.take() {
                job.abort();
            }
            return Ok(json!({"ended":true}));
        }
        let save_audio = action == "save-audio";
        if save_audio && (entry.asset.kind != "audio" || entry.job.is_some()) {
            return Err(STALE);
        }
        #[cfg(target_os = "linux")]
        if let Some(player) = self.player.as_mut().filter(|p| p.id == id) {
            if save_audio {
                return Err(STALE);
            }
            let mut result = player.poll(action).await;
            if animation
                && let Ok(value) = &mut result
                && value["ended"] == true
                && let Ok(poster) = Poster::take(player)
            {
                let still = entry.retain_frame(poster);
                value["frame"] = still["frame"].clone();
                value["ratio"] = still["ratio"].clone();
            }
            if !result.as_ref().is_ok_and(|v| v["ended"] != true) {
                self.player = None;
            }
            return result;
        }
        if let Some(saved) = &entry.saved
            && !saved.intact()
        {
            entry.saved = None;
            entry.ready = None;
        }
        if action == "open-document" {
            entry
                .saved
                .as_ref()
                .ok_or("Download the file again.")?
                .open()?;
        }
        if (save_audio || action == "open-document")
            && let Some(saved) = &entry.saved
        {
            return Ok(json!({"saved":saved.name,"pdf":saved.pdf}));
        }
        if !play
            && entry.job.is_none()
            && let Some(card) = &entry.ready
        {
            let mut value = card.clone();
            if animation && action == "poll-media" {
                value["ended"] = true.into();
            }
            return Ok(value);
        }
        if (action == "load-media" || save_audio || play) && entry.job.is_none() {
            let path = entry.preview.clone();
            entry.job = Some(tokio::spawn(fetch(
                room.client(),
                entry.asset.clone(),
                path,
                save_audio,
                animation && !play,
            )));
        }
        if entry.job.as_ref().is_none_or(|job| !job.is_finished()) {
            return Ok(if entry.job.is_some() {
                json!({"loading":true})
            } else {
                json!({"ended":true})
            });
        }
        let loaded = entry
            .job
            .take()
            .ok_or(FAILED)?
            .await
            .map_err(|_| FAILED)??;
        match loaded {
            Data::Poster(poster) => Ok(entry.retain_frame(poster)),
            Data::Card(value) => {
                entry.ready = Some(value.clone());
                Ok(value)
            }
            Data::Document(saved) => {
                let info = json!({"saved":saved.name,"pdf":saved.pdf});
                entry.saved = Some(saved);
                if entry.asset.kind == "file" {
                    entry.ready = Some(info.clone());
                }
                Ok(info)
            }
            #[cfg(target_os = "linux")]
            Data::Clip(data) => {
                self.player = None;
                self.player = Some(Player::open(
                    id,
                    data,
                    match entry.asset.kind {
                        "video" => cerebro_media::VIDEO,
                        "animation" => cerebro_media::SILENT,
                        _ => cerebro_media::AUDIO,
                    },
                    &self.dir,
                )?);
                Ok(json!({"loading":true}))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn without_a_sandbox_clips_need_explicit_downloads() -> Result<()> {
        for (msgtype, file) in [
            ("m.audio", "voice.ogg"),
            ("m.video", "clip.mp4"),
            ("m.file", "clip.gif"),
        ] {
            let event = json!({"msgtype":msgtype,"body":file,"url":"mxc://example.org/a"});
            let asset = Asset::parse_for(&event, &json!({}), false).ok_or(FAILED)?;
            assert_eq!(asset.kind, "file");
            assert_eq!(asset.save_as.as_deref(), Some(file));
            assert!(asset.audio.is_none());
        }
        let gif = json!({"msgtype":"m.image","body":"demo.gif","url":"mxc://example.org/b"});
        assert_eq!(
            Asset::parse_for(&gif, &json!({}), false)
                .ok_or(FAILED)?
                .kind,
            "image"
        );
        Ok(())
    }
    #[test]
    fn animation_needs_a_gif_or_bridge_metadata() -> Result<()> {
        let mut video = json!({"msgtype":"m.video","body":"signal-2000-01-01-090000.mp4",
            "info":{"mimetype":"video/mp4","fi.mau.autoplay":true}});
        assert!(!animation(&video));
        video["info"]["fi.mau.gif"] = true.into();
        assert!(animation(&video));
        video["url"] = "mxc://example.org/clip".into();
        let clip = Asset::parse_for(&video, &json!({}), true).ok_or(FAILED)?;
        assert_eq!(clip.kind, "animation");
        assert_eq!(clip.save_as.as_deref(), video["body"].as_str());
        video["info"]["thumbnail_url"] = "mxc://example.org/thumb".into();
        let clip = Asset::parse_for(&video, &json!({}), true).ok_or(FAILED)?;
        assert!(matches!(clip.thumbnail, Some(MediaSource::Plain(_))));
        video["filename"] = "demo.mp4".into();
        video["body"] = "Caption".into();
        assert_eq!(
            download_name(&video, "animation").as_deref(),
            Some("demo.mp4")
        );
        assert!(Asset::parse(&video, &json!({"locked":true})).is_none());
        video["info"] = json!({"fi.mau.loop":true,"fi.mau.autoplay":true,
            "fi.mau.no_audio":true,"fi.mau.hide_controls":true});
        assert!(animation(&video));
        assert!(animation(
            &json!({"msgtype":"m.image","info":{"mimetype":"image/gif"}})
        ));
        assert!(animation(
            &json!({"msgtype":"m.file","filename":"test.GIF"})
        ));
        assert!(!animation(&json!({"msgtype":"m.text","body":"test.gif"})));
        Ok(())
    }
    #[tokio::test]
    async fn image_poster_survives_a_missing_worker_and_is_cleaned_up() -> Result<()> {
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(40, 20)
            .write_to(&mut buf, image::ImageFormat::Gif)
            .map_err(|_| IO)?;
        let dir = std::env::temp_dir();
        let still = Poster::image(buf.into_inner(), &dir).await?;
        let path = still.0.clone();
        assert_eq!(image::image_dimensions(&path).map_err(|_| IO)?, (40, 20));
        assert_eq!(still.1["ratio"], 0.5);
        drop(still);
        assert!(!path.exists());
        Ok(())
    }
    fn document_source() -> Result<MediaSource> {
        let source = json!({"url":"mxc://example.org/id","key":{"kty":"oct",
            "key_ops":["encrypt","decrypt"],"alg":"A256CTR",
            "k":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","ext":true},
            "iv":"AAAAAAAAAAAAAAAAAAAAAA","hashes":{"sha256":"EuI+ViYGHrqaeWuQwOTDd+F5J3ouVcom8kivnZLx8Oc"},"v":"v2"});
        let content = json!({"msgtype":"m.file","file":source,"body":"Notes.pdf"});
        let asset = Asset::parse(&content, &json!({})).ok_or(FAILED)?;
        asset.source.ok_or(FAILED)
    }

    // A test server can leave the body incomplete. Rejecting excess bytes must
    // never depend on a subsequent chunk or a clean end of stream.
    async fn fixture(response: &[u8], limit: usize, legacy: bool) -> Result<Vec<u8>> {
        fixture_request(response, limit, usize::from(legacy), false).await
    }

    async fn fixture_request(
        response: &[u8],
        limit: usize,
        missing: usize,
        avatar: bool,
    ) -> Result<Vec<u8>> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| IO)?;
        let addr = listener.local_addr().map_err(|_| IO)?;
        let server = Url::parse(&format!("https://{addr}")).map_err(|_| IO)?;
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| IO)?;
        let get = |mut url: Url| {
            // Only the local fixture uses plain HTTP.
            assert_eq!(url.host_str(), Some("127.0.0.1"));
            assert!(url.set_scheme("http").is_ok());
            http.get(url)
        };
        let serve = async {
            for attempt in 0..=missing {
                let (tcp, _) = listener.accept().await.map_err(|_| IO)?;
                let mut connection = BufReader::new(tcp);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    if connection.read_line(&mut headers).await.map_err(|_| IO)? == 0 {
                        return Err(IO);
                    }
                }
                let legacy = attempt >= if avatar { 2 } else { 1 };
                let prefix = if legacy {
                    "media/v3"
                } else {
                    "client/v1/media"
                };
                let path = if avatar && attempt % 2 == 0 {
                    "thumbnail/example.org/id?width=80&height=80&method=crop"
                } else {
                    "download/example.org/id"
                };
                assert!(headers.starts_with(&format!("GET /_matrix/{prefix}/{path} ")));
                assert_eq!(
                    headers
                        .to_ascii_lowercase()
                        .contains("authorization: bearer fixture"),
                    !legacy
                );
                if attempt < missing {
                    let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\
                        Connection: close\r\n\r\n";
                    connection.write_all(missing).await.map_err(|_| IO)?;
                    continue;
                }
                connection.write_all(response).await.map_err(|_| IO)?;
                // Return the live socket so join! holds it open while reading.
                return Ok(connection);
            }
            Err(IO)
        };
        let (source, thumb) = if avatar {
            (
                MediaSource::Plain(OwnedMxcUri::from("mxc://example.org/id")),
                Thumbnail::Avatar,
            )
        } else {
            // Encrypted media always uses the original even if asked for a preview.
            (document_source()?, Thumbnail::Preview)
        };
        let request = download(server, "fixture", get, source, Some(thumb), limit);
        let (sent, result) = timeout(Duration::from_secs(3), async {
            tokio::join!(serve, request)
        })
        .await
        .map_err(|_| "Timed out waiting for the rest of the attachment.")?;
        sent?;
        result
    }

    #[tokio::test]
    async fn missing_avatar_crop_uses_authenticated_original_under_the_same_limit() -> Result<()> {
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(40, 20)
            .write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|_| IO)?;
        let png = buf.into_inner();
        let mut body = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            png.len()
        )
        .into_bytes();
        body.extend_from_slice(&png);
        for missing in 0..=3 {
            let bytes = fixture_request(&body, png.len(), missing, true).await?;
            let thumbnail = crate::avatars::square_png(&bytes, 80).ok_or(IO)?;
            assert_eq!(
                image::load_from_memory(&thumbnail).map_err(|_| IO)?.width(),
                80
            );
        }
        assert_eq!(
            fixture_request(&body, png.len() - 1, 1, true).await,
            Err(TOO_LARGE)
        );
        for status in ["403 Forbidden", "302 Found", "429 Too Many Requests"] {
            let blocked =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            assert_eq!(
                fixture_request(blocked.as_bytes(), 512, 0, true).await,
                Err(FAILED)
            );
        }
        Ok(())
    }

    // SDK interoperability fixture for the 15-byte PDF, with zero key and IV.
    const PDF: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n\
        \xf9\xc5\x84\x3e\x8f\x71\xa7\xbe\xa7\x6d\x87\x51\xdd\xc2\x2a";

    #[tokio::test]
    async fn encrypted_document_download_uses_the_original_and_decrypts_it() -> Result<()> {
        for legacy in [false, true] {
            assert_eq!(fixture(PDF, 15, legacy).await?, b"%PDF-1.7\n%%EOF\n");
        }
        Ok(())
    }

    #[tokio::test]
    async fn encrypted_download_rejects_oversize_without_waiting_for_eof() {
        let headers = b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\n";
        let unframed = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n12345678abcdefgh";
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
            8\r\n12345678\r\n8\r\nabcdefgh\r\n";
        for legacy in [false, true] {
            assert_eq!(fixture(headers, 15, legacy).await, Err(TOO_LARGE));
            assert_eq!(fixture(unframed, 15, legacy).await, Err(TOO_LARGE));
            assert_eq!(fixture(chunked, 15, legacy).await, Err(TOO_LARGE));
        }
    }

    #[tokio::test]
    async fn encrypted_download_stops_on_denial_or_redirect() {
        let denied = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
        let redirect = b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /other\r\n\
            Content-Length: 0\r\n\r\n";
        assert_eq!(fixture(denied, 15, false).await, Err(FAILED));
        assert_eq!(fixture(redirect, 15, false).await, Err(FAILED));
    }

    #[tokio::test]
    async fn encrypted_download_requires_integrity_even_at_the_exact_limit() -> Result<()> {
        let mut damaged = PDF.to_vec();
        *damaged.last_mut().ok_or(IO)? ^= 1;
        assert_eq!(fixture(&damaged, 15, false).await, Err(FAILED));
        Ok(())
    }

    #[test]
    fn documents_are_visible_without_auto_download_or_key_disclosure() -> Result<()> {
        let scope = Uuid::new_v4();
        let mut gallery = Gallery::default();
        let source = json!({"url":"mxc://example.org/id","key":{"kty":"oct",
            "key_ops":["encrypt","decrypt"],"alg":"A256CTR",
            "k":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","ext":true},
            "iv":"AAAAAAAAAAAAAAAAAAAAAA","hashes":{"sha256":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"},"v":"v2"});
        let content = json!({"msgtype":"m.file","file":source,"body":"Caption","filename":"Notes.pdf",
            "info":{"mimetype":"application/pdf","size":42}});
        let asset = Asset::parse(&content, &json!({})).ok_or(FAILED)?;
        let mut rows = [json!({"event":"one","text":"Caption"})];
        gallery.register(
            scope,
            &mut rows,
            HashMap::from([("one".into(), asset)]),
            true,
        );
        let card = &rows[0]["asset"];
        assert_eq!(card["kind"], "file");
        assert_eq!(card["name"], "Notes.pdf");
        assert_eq!(card["bytes"], 42);
        assert_eq!(card["auto"], false);
        assert!(!card.to_string().contains("mxc:"));
        assert!(!card.to_string().contains("AAAA"));
        assert!(Asset::parse(&content, &json!({"locked":true})).is_none());
        let plain = json!({"msgtype":"m.file","url":"mxc://example.org/id","body":"other.bin"});
        assert_eq!(
            Asset::parse(&plain, &json!({}))
                .ok_or(FAILED)?
                .save_as
                .as_deref(),
            Some("other.bin")
        );
        Ok(())
    }

    #[test]
    fn links_are_http_and_images_come_from_matrix() {
        assert!(link("file:///etc/hosts https://alice:pw@example.com/").is_none());
        assert_eq!(
            link("[read](https://example.com/a).")
                .map(|u| u.to_string())
                .as_deref(),
            Some("https://example.com/a")
        );
        let (text, uri) = card(r#"{"og:title":"Hello","og:image":"https://example.org/tracker"}"#)
            .unwrap_or_default();
        assert_eq!(text["title"], "Hello");
        assert!(uri.is_none());
    }
    fn fixture_picture(w: u32, h: u32) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(w, h)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|_| FAILED)?;
        Ok(bytes.into_inner())
    }

    #[test]
    fn viewer_preserves_detail_and_bounds_the_clipboard_png() -> Result<()> {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).map_err(|_| IO)?;
        let raw = fixture_picture(2160, 64)?;
        let path = dir.join("input.png");
        let small = render(&raw, &path)?;
        assert_eq!(small["w"], 1080);
        assert_eq!(small["larger"], true);
        let full = render_picture(&raw, &path, true)?;
        assert_eq!(full["larger"], false);
        assert_eq!(image::image_dimensions(&path).map_err(|_| IO)?, (2160, 64));
        let capped = render_picture(&fixture_picture(40, 5120)?, &path, true)?;
        assert_eq!(capped["h"], 4096);
        assert_eq!(capped["w"], 32);
        assert!(render_picture(&fixture_picture(1, 8193)?, &path, true).is_err());
        fs::remove_dir_all(dir).map_err(|_| IO)?;

        let data = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(128, 128, |x, y| {
            image::Rgba([x as u8, y as u8, (x * y) as u8, 180])
        }));
        let (png, w, h) = encode_display(data, 8192)?;
        assert!(png.len() <= 8192 && w < 128 && w == h);
        let pic = image::load_from_memory(&png).map_err(|_| FAILED)?;
        assert_eq!(pic.width(), w);
        assert!(pic.color().has_alpha());
        Ok(())
    }

    #[tokio::test]
    async fn only_registered_room_photos_can_open_or_copy() -> Result<()> {
        use matrix_sdk::ruma::api::MatrixVersion;
        let client = Client::builder()
            .homeserver_url("https://example.invalid")
            .server_versions([MatrixVersion::V1_11])
            .build()
            .await
            .map_err(|_| FAILED)?;
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut gallery = Gallery::new(&root)?;
        let scope = Uuid::new_v4();
        let msg = json!({"msgtype":"m.image","url":"mxc://example.invalid/photo"});
        let asset = Asset::parse(&msg, &json!({})).ok_or(FAILED)?;
        let mut items = [json!({"event":"one"})];
        gallery.register(
            scope,
            &mut items,
            HashMap::from([("one".into(), asset)]),
            false,
        );
        let id = *gallery.entries.keys().next().ok_or(STALE)?;
        assert_eq!(
            gallery.picture(client.clone(), scope, id, false).await,
            Err(STALE)
        );
        let entry = gallery.entries.get_mut(&id).ok_or(STALE)?;
        let preview = render(&fixture_picture(36, 14)?, &entry.preview)?;
        entry.ready = Some(json!({"picture":preview}));
        let result = gallery.picture(client.clone(), scope, id, false).await?;
        assert_eq!(result["picture"], preview);
        for copy in [true, false] {
            assert_eq!(
                gallery
                    .picture(client.clone(), Uuid::new_v4(), id, copy)
                    .await,
                Err(STALE)
            );
        }
        let entry = gallery.entries.get_mut(&id).ok_or(STALE)?;
        entry.asset.kind = "link";
        for copy in [true, false] {
            assert_eq!(
                gallery.picture(client.clone(), scope, id, copy).await,
                Err(STALE)
            );
        }
        let entry = gallery.entries.get_mut(&id).ok_or(STALE)?;
        entry.asset.kind = "image";
        entry.ready = Some(json!({"picture":{"larger":true}}));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job = tokio::spawn(async move { rx.await.map_err(|_| FAILED) });
        gallery.detail = Some(Detail {
            id,
            state: DetailState::Loading(job),
        });
        let result = gallery.picture(client.clone(), scope, id, false).await?;
        assert_eq!(result["loading"], true);
        let path = gallery.dir.join("large.png");
        let info = render_picture(&fixture_picture(1350, 50)?, &path, true)?;
        tx.send(Poster(path.clone(), info.clone()))
            .map_err(|_| FAILED)?;
        let result = timeout(Duration::from_secs(3), async {
            loop {
                let result = gallery.picture(client.clone(), scope, id, false).await?;
                if result["loading"] != true {
                    return Result::Ok(result);
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .map_err(|_| FAILED)??;
        assert_eq!(result["picture"], info);
        gallery.register(scope, &mut [], HashMap::new(), false);
        assert!(!path.exists());
        assert_eq!(gallery.picture(client, scope, id, true).await, Err(STALE));
        fs::remove_dir_all(root).map_err(|_| IO)?;
        Ok(())
    }

    #[test]
    fn removing_an_event_removes_its_private_preview() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut gallery = Gallery::new(&root)?;
        let scope = Uuid::new_v4();
        let msg = json!({"msgtype":"m.image","url":"mxc://example.org/photo"});
        let asset = Asset::parse(&msg, &json!({})).ok_or(FAILED)?;
        let mut items = [json!({"event":"one"})];
        gallery.register(
            scope,
            &mut items,
            HashMap::from([("one".into(), asset)]),
            false,
        );
        let path = gallery
            .entries
            .values()
            .next()
            .ok_or(FAILED)?
            .preview
            .clone();
        write(&path, b"fixture", 0o600)?;
        let again = Asset::parse(&msg, &json!({})).ok_or(FAILED)?;
        gallery.register(
            scope,
            &mut items,
            HashMap::from([("one".into(), again)]),
            false,
        );
        let retained = path.exists();
        gallery.register(scope, &mut [], HashMap::new(), false);
        assert!(!path.exists());
        fs::remove_dir_all(root).map_err(|_| IO)?;
        assert!(retained, "a history refresh removed the visible image");
        Ok(())
    }

    #[test]
    fn local_previews_keep_private_urls_local() -> Result<()> {
        let url = "https://example.org/release-notes";
        let msg = json!({"msgtype":"m.text","body":url,
            "com.beeper.linkpreviews":[{"matched_url":"https://example.org/other","og:title":"wrong"},
            {"matched_url":url,"og:title":"Notes","og:image":"https://tracker.test/pixel"}]});
        let item = json!({"event":"one","text":url});
        let mut items = [item.clone()];
        let a = Asset::parse(&msg, &item).ok_or(FAILED)?;
        let parsed = a.url.as_ref().ok_or(FAILED)?;
        assert_eq!(local_title(parsed), "release notes");
        assert!(automatic(parsed));
        let mut gallery = Gallery::default();
        gallery.register(
            Uuid::new_v4(),
            &mut items,
            HashMap::from([("one".into(), a)]),
            false,
        );
        assert_eq!(
            items[0]["asset"]["card"],
            json!({"title":"Notes","description":""})
        );
        assert_eq!(items[0]["asset"]["auto"], false);
        for s in [
            "http://example.org/",
            "https://example.org/?key=abc",
            "https://127.0.0.1/test",
            "https://dev.internal/",
            "https://example.org/#private",
            "https://example.org/reset/code",
            "https://groupme.com/join_group/123/abc",
            "https://service.example.ts.net/a",
            "https://example.org/%69nvite/private",
        ] {
            assert!(!automatic(&link(s).ok_or(FAILED)?));
        }
        Ok(())
    }
    #[test]
    fn regression_embedded_matrix_picture_stays_in_the_worker() -> Result<()> {
        let url = "https://example.org/notes";
        let content = json!({"msgtype":"m.text","body":url,
             "com.beeper.linkpreviews":[{"matched_url":url,
             "og:site_name":"Daily   News","og:title":"Two\nwords",
             "og:image":"mxc://example.org/photo"}]});
        let item = json!({"event":"one","text":url});
        let asset = Asset::parse(&content, &item).ok_or(FAILED)?;
        assert!(asset.source.is_some());
        let detail = asset.embedded.ok_or(FAILED)?;
        assert_eq!(detail["site"], "Daily News");
        assert_eq!(detail["title"], "Two words");
        assert!(!detail.to_string().contains("mxc://"));
        Ok(())
    }

    #[test]
    fn preview_download_stays_on_its_homeserver_and_stops_at_the_limit() -> Result<()> {
        let server = Url::parse("https://matrix.example.org/hs/").map_err(|_| FAILED)?;
        let uri = OwnedMxcUri::from("mxc://elsewhere.example.org/abcd");
        let avatar = media_url(server.clone(), &uri, Some(Thumbnail::Avatar), false)?;
        assert_eq!(avatar.query(), Some("width=80&height=80&method=crop"));
        let url = media_url(server.clone(), &uri, Some(Thumbnail::Preview), false)?;
        assert_eq!(url.query(), Some("width=480&height=300&method=scale"));
        assert_eq!(url.host_str(), server.host_str());
        assert_eq!(
            url.path(),
            "/hs/_matrix/client/v1/media/thumbnail/elsewhere.example.org/abcd"
        );
        assert!(
            media_url(
                server,
                &OwnedMxcUri::from("mxc://elsewhere.example.org/.."),
                Some(Thumbnail::Preview),
                false
            )
            .is_err()
        );
        let mut buf = Vec::new();
        append(&mut buf, &[1, 2], 3)?;
        assert_eq!(append(&mut buf, &[3, 4], 3), Err(TOO_LARGE));
        assert_eq!(buf, [1, 2]);
        append(&mut buf, &[3], 3)?;
        assert_eq!(buf, [1, 2, 3]);
        assert!(buf.capacity() <= 3);
        Ok(())
    }

    #[test]
    fn audio_track_uses_bounded_matrix_metadata() {
        let long = vec![2000u32; 4096];
        let content = json!({"info":{"duration":1200},
            "org.matrix.msc1767.audio":{"duration":3_281_000,"waveform":long}});
        let audio = audio_info(&content);
        assert_eq!(audio["duration"], 3281.0);
        assert_eq!(audio["waveform"], json!(vec![1024; 64]));
        assert_eq!(
            audio_info(&json!({"info":{"duration":1250}}))["duration"],
            1.25
        );
        let mut peaks = vec![0; 128];
        peaks[1] = 720;
        peaks[127] = 310;
        let audio = audio_info(&json!({"m.audio":{"waveform":peaks}}));
        assert_eq!(audio["waveform"][0], 720);
        assert_eq!(audio["waveform"][63], 310);
        let invalid = json!({"info":{"duration":-8,"waveform":vec![1;4097]}});
        assert_eq!(audio_info(&invalid), json!({"duration":null,"waveform":[]}));
    }

    #[test]
    fn audio_downloads_cannot_inherit_an_unrelated_extension() {
        for (input, expected) in [
            ("clip.mp3", "clip.mp3"),
            ("message", "Recording.mp3"),
            ("app.desktop", "Recording.mp3"),
            ("receipt.pdf", "Recording.mp3"),
        ] {
            let content = json!({"body":input, "info":{"mimetype":"audio/mpeg"}});
            assert_eq!(download_name(&content, "audio").as_deref(), Some(expected));
        }
    }

    #[test]
    fn recordings_sent_as_files_and_nested_cards() -> Result<()> {
        assert_eq!(file_kind(&json!({"body":"voice.OPUS"})), "audio");
        assert_eq!(
            file_kind(&json!({"filename":"demo.mp4","body":"a caption"})),
            "video"
        );
        assert_eq!(
            file_kind(&json!({"info":{"mimetype":"audio/ogg; codecs=opus"}})),
            "audio"
        );
        assert_eq!(
            file_kind(&json!({"info":{"mimetype":"application/pdf"},"body":"x.mp3"})),
            "file"
        );
        let url = "https://example.org/A%20story_(part_2)";
        let parsed = link(&format!("[story]({url}).")).ok_or(FAILED)?;
        assert_eq!(link(&format!("Read {url}!")), Some(parsed.clone()));
        assert_eq!(parsed.as_str(), url);
        assert_eq!(local_title(&parsed), "A story (part 2)");
        let msg = json!({"m.link_previews":[{"url":url,
           "preview":{"title":"A title","site_name":"A site","description":"Summary",
              "image":{"url":"mxc://example.org/image"},"og:url":"https://other.org"}}]});
        let (data, image) = embedded(&msg, &parsed).ok_or(FAILED)?;
        assert_eq!(
            data,
            json!({"title":"A title","description":"Summary","site":"A site"})
        );
        assert!(matches!(image, Some(MediaSource::Plain(_))));
        assert!(embedded(&msg, &link("https://other.org").ok_or(FAILED)?).is_none());
        Ok(())
    }

    #[test]
    fn locked_attachments_are_hidden() {
        let c = json!({"msgtype":"m.image","url":"mxc://example.org/test"});
        assert!(Asset::parse(&c, &json!({"locked":true})).is_none());
        assert!(Asset::parse(&c, &json!({})).is_some());
    }
}
