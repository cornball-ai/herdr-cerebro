// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Minimal libmpv client API. No loader or decoder code in the Matrix process.
use cerebro_media::{HEIGHT, Status, WIDTH};
use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io::{self, Error},
    ptr, slice,
};

type Handle = *mut c_void;
type Args = *const *const c_char;
type Create = unsafe extern "C" fn() -> Handle;
type Init = unsafe extern "C" fn(Handle) -> c_int;
type Destroy = unsafe extern "C" fn(Handle);
type OptionString = unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int;
type Get = unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
type Command = unsafe extern "C" fn(Handle, Args) -> c_int;
type CommandRet = unsafe extern "C" fn(Handle, Args, *mut Node) -> c_int;
type FreeNode = unsafe extern "C" fn(*mut Node);

pub struct Api {
    create: Create,
    init: Init,
    destroy: Destroy,
    option: OptionString,
    get: Get,
    command: Command,
    capture: CommandRet,
    free: FreeNode,
    _lib: Library,
}

impl Api {
    pub fn load() -> io::Result<Self> {
        fn missing(_: libloading::Error) -> Error {
            Error::other("missing libmpv API")
        }
        // SAFETY: the worker starts in / with a cleared environment. Resolve
        // SONAME 2 through the system loader before receiving any media.
        // Signatures follow mpv/client.h. The handle outlives all calls.
        unsafe {
            let lib = Library::open(Some("libmpv.so.2"), RTLD_NOW | RTLD_LOCAL).map_err(missing)?;
            let configure = lib
                .get::<unsafe extern "C" fn() -> c_int>(b"snd_config_update")
                .map_err(missing)?;
            if configure() < 0 {
                return Err(Error::other("alsa configuration"));
            }
            Ok(Self {
                create: *lib.get(b"mpv_create").map_err(missing)?,
                init: *lib.get(b"mpv_initialize").map_err(missing)?,
                destroy: *lib.get(b"mpv_terminate_destroy").map_err(missing)?,
                option: *lib.get(b"mpv_set_option_string").map_err(missing)?,
                get: *lib.get(b"mpv_get_property").map_err(missing)?,
                command: *lib.get(b"mpv_command").map_err(missing)?,
                capture: *lib.get(b"mpv_command_ret").map_err(missing)?,
                free: *lib.get(b"mpv_free_node_contents").map_err(missing)?,
                _lib: lib,
            })
        }
    }
}

pub struct Player<'a> {
    api: &'a Api,
    handle: Handle,
}

impl Drop for Player<'_> {
    fn drop(&mut self) {
        // SAFETY: we exclusively own the handle until this call returns.
        unsafe {
            (self.api.destroy)(self.handle);
        }
    }
}

impl<'a> Player<'a> {
    pub fn start(api: &'a Api, fd: i32, format: &str, mode: u8) -> io::Result<Self> {
        let video = mode != cerebro_media::AUDIO;
        let silent = matches!(mode, cerebro_media::SILENT | cerebro_media::STILL);
        // SAFETY: the library is loaded and we're inside the sandbox.
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(Error::other("create"));
        }
        let player = Self { api, handle };
        for (key, value) in [
            ("config", "no"),
            ("terminal", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("osc", "no"),
            ("input-terminal", "no"),
            ("sub-auto", "no"),
            ("audio-file-auto", "no"),
            ("cover-art-auto", "no"),
            ("access-references", "no"),
            ("resume-playback", "no"),
            ("save-position-on-quit", "no"),
            ("demuxer", "lavf"),
            ("demuxer-lavf-format", format),
            ("demuxer-lavf-o", "protocol_whitelist=file,enable_drefs=0"),
            ("audio-display", "no"),
            ("aid", if silent { "no" } else { "auto" }),
            (
                "pause",
                if mode == cerebro_media::STILL {
                    "yes"
                } else {
                    "no"
                },
            ),
            ("loop-file", "no"),
            ("vo", "null"),
            ("hwdec", "no"),
            ("vd-lavc-threads", "2"),
            ("ao", "alsa"),
            ("alsa-buffer-time", "40000"),
            ("alsa-periods", "4"),
            ("alsa-non-interleaved", "no"),
            ("audio-format", "s16"),
            ("audio-channels", "stereo"),
            ("audio-samplerate", "48000"),
            ("audio-buffer", "0.04"),
            ("keep-open", "yes"),
            if video {
                (
                    "vf",
                    "lavfi=[scale=640:480:force_original_aspect_ratio=decrease]",
                )
            } else {
                ("vid", "no")
            },
        ] {
            let name = CString::new(key)?;
            let value = CString::new(value)?;
            // SAFETY: live uninitialized handle, both strings live through the call.
            if unsafe { (api.option)(handle, name.as_ptr(), value.as_ptr()) } < 0 {
                return Err(Error::other(key));
            }
        }
        // SAFETY: initialization runs once on a handle with all options set.
        if unsafe { (api.init)(handle) } < 0 {
            return Err(Error::other("init"));
        }
        let path = CString::new(format!("fd://{fd}"))?;
        player.command(&[c"loadfile", &path])?;
        Ok(player)
    }

    pub fn command(&self, args: &[&CStr]) -> io::Result<()> {
        let mut argv: Vec<_> = args.iter().map(|s| s.as_ptr()).collect();
        argv.push(ptr::null());
        // SAFETY: null-terminated vector of borrowed strings, synchronous call.
        if unsafe { (self.api.command)(self.handle, argv.as_ptr()) } < 0 {
            return Err(Error::other("command"));
        }
        Ok(())
    }

    pub fn number(&self, key: &CStr) -> Option<f64> {
        let mut value = 0.0_f64;
        // SAFETY: MPV_FORMAT_DOUBLE writes one f64 on success.
        let rc = unsafe { (self.api.get)(self.handle, key.as_ptr(), 5, (&raw mut value).cast()) };
        (rc >= 0 && value.is_finite()).then_some(value.max(0.0))
    }

    pub fn flag(&self, key: &CStr) -> bool {
        let mut value = 0_i32;
        // SAFETY: MPV_FORMAT_FLAG writes one int on success.
        let rc = unsafe { (self.api.get)(self.handle, key.as_ptr(), 3, (&raw mut value).cast()) };
        rc >= 0 && value != 0
    }

    pub fn screenshot(&self, status: &mut Status) -> bool {
        let args = [c"screenshot-raw".as_ptr(), c"video".as_ptr(), ptr::null()];
        let mut node = Node {
            value: Data { number: 0 },
            kind: 0,
        };
        // SAFETY: mpv owns each successful result until free_node_contents.
        // Copy the data while the node and all child pointers are live.
        unsafe {
            if (self.api.capture)(self.handle, args.as_ptr(), &mut node) < 0 {
                return false;
            }
            let copied = copy_frame(&node, status);
            (self.api.free)(&mut node);
            copied.is_some()
        }
    }
}

// Subset of mpv_node, mpv_node_list and mpv_byte_array (client.h).
#[repr(C)]
union Data {
    number: i64,
    list: *const List,
    bytes: *const Bytes,
    string: *const c_char,
}
#[repr(C)]
struct Node {
    value: Data,
    kind: c_int,
}
#[repr(C)]
struct List {
    count: c_int,
    values: *const Node,
    keys: *const *const c_char,
}
#[repr(C)]
struct Bytes {
    data: *const u8,
    size: usize,
}

unsafe fn copy_frame(node: &Node, out: &mut Status) -> Option<()> {
    if node.kind != 8 {
        return None;
    }
    // SAFETY: a successful MPV_FORMAT_NODE_MAP has count initialized keys
    // and nodes, with union members determined by their format tags.
    unsafe {
        let list = node.value.list.as_ref()?;
        if !(1..=32).contains(&list.count) {
            return None;
        }
        let keys = slice::from_raw_parts(list.keys, list.count as usize);
        let values = slice::from_raw_parts(list.values, list.count as usize);
        let field = |name: &CStr, kind| {
            let i = keys.iter().position(|k| CStr::from_ptr(*k) == name)?;
            (values[i].kind == kind).then_some(&values[i].value)
        };
        let width = u16::try_from(field(c"w", 4)?.number).ok()?;
        let height = u16::try_from(field(c"h", 4)?.number).ok()?;
        let stride = usize::try_from(field(c"stride", 4)?.number).ok()?;
        let format = CStr::from_ptr(field(c"format", 1)?.string);
        let bytes = field(c"data", 9)?.bytes.as_ref()?;
        let row = usize::from(width) * 4;
        if !(1..=WIDTH).contains(&width)
            || !(1..=HEIGHT).contains(&height)
            || !matches!(format.to_bytes(), b"bgr0" | b"bgra")
            || stride < row
            || stride > 8192
            || stride * usize::from(height) > bytes.size
        {
            return None;
        }
        out.width = width;
        out.height = height;
        for y in 0..usize::from(height) {
            out.bgra
                .extend_from_slice(slice::from_raw_parts(bytes.data.add(y * stride), row));
        }
        Some(())
    }
}
