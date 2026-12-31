// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local files used for the desktop handoff. Inspect the actual handle,
//! including the volume and file ID, before trusting a selection.
use crate::{IO, Result};
use std::{
    fs::{self, File},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, Prefix},
};
use winapi_util::file;

const REPARSE: u32 = 0x400;
const OPEN_REPARSE: u32 = 0x0020_0000;

pub fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path.components().all(|c| match c {
            Component::ParentDir => false,
            Component::Normal(s) => !s.as_encoded_bytes().contains(&b':'),
            _ => true,
        })
}

pub fn ordinary(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & REPARSE == 0
}

pub fn directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|_| IO)?;
    if local(path) && meta.is_dir() && ordinary(&meta) {
        Ok(())
    } else {
        Err(IO)
    }
}

pub fn open_regular(path: &Path) -> Result<File> {
    if !local(path) {
        return Err(IO);
    }
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE)
        .open(path)
        .map_err(|_| IO)?;
    identity(&file)?;
    Ok(file)
}

pub fn identity(handle: &File) -> Result<String> {
    let meta = handle.metadata().map_err(|_| IO)?;
    if !meta.is_file() || !ordinary(&meta) || !file::typ(handle).is_ok_and(|ty| ty.is_disk()) {
        return Err(IO);
    }
    let info = file::information(handle).map_err(|_| IO)?;
    if info.number_of_links() != 1 || info.file_index() == 0 {
        return Err(IO);
    }
    Ok(format!(
        "{}:{}:{}:{}:{}",
        info.volume_serial_number(),
        info.file_index(),
        info.file_size(),
        info.creation_time().ok_or(IO)?,
        info.last_write_time().ok_or(IO)?
    ))
}

#[test]
fn local_paths_exclude_devices_shares_and_alternate_streams() {
    assert!(local(Path::new(r"C:\Users\Example Name\a.txt")));
    for bad in [
        r"\\server\share\file",
        r"\\.\pipe\other",
        r"C:\foo.txt:bar",
        r"..\foo",
        r"C:\dir\..\other",
    ] {
        assert!(!local(Path::new(bad)));
    }
}
