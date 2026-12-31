// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Matrix account, room and call services for the stock Herdr mods.
use cerebro_core::{
    IO, Result, app_home, clipboard, dictate, draft, ensure, files, read_json, save, write,
};

mod auth;
mod avatars;
mod call_video;
mod calls;
mod create;
mod download;
mod edits;
mod history;
pub mod launch;
mod media;
#[cfg(feature = "mirror")]
pub mod mirror;
mod player;
mod room_settings;
pub mod service;
mod settings;
mod speakers;
mod verification;
