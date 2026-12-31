// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The file picker supplies the path. Check the same file again on Send.
use crate::{Result, draft};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

const INVALID: &str = "Choose a regular file up to 64 MiB.";
const CHANGED: &str = "The file changed. Attach it again.";
const MAX: u64 = 64 * 1024 * 1024;

fn description(path: &Path, meta: &fs::Metadata, stamp: String) -> Result<Value> {
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    if !path.is_absolute()
        || name.chars().any(char::is_control)
        || !meta.is_file()
        || !(1..=MAX).contains(&meta.len())
    {
        return Err(INVALID);
    }
    Ok(json!({"name":name,"path":path,"bytes":meta.len(),"stamp":stamp}))
}

#[cfg(unix)]
pub(crate) fn describe(path: &Path, meta: &fs::Metadata) -> Result<Value> {
    use std::os::unix::fs::MetadataExt;
    let stamp = format!(
        "{}:{}:{}:{}:{}",
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.ctime(),
        meta.ctime_nsec()
    );
    description(path, meta, stamp)
}

fn opened(path: &Path, file: &File) -> Result<Value> {
    let meta = file.metadata().map_err(|_| CHANGED)?;
    #[cfg(unix)]
    return describe(path, &meta);
    #[cfg(windows)]
    description(
        path,
        &meta,
        crate::windows::identity(file).map_err(|_| INVALID)?,
    )
}

fn inspect(path: &Path) -> Result<Value> {
    #[cfg(windows)]
    return opened(
        path,
        &crate::windows::open_regular(path).map_err(|_| INVALID)?,
    );
    #[cfg(unix)]
    describe(path, &fs::symlink_metadata(path).map_err(|_| INVALID)?)
}

pub fn pick(id: Option<&str>) -> Result<Value> {
    let ticket = draft::take_body(id.ok_or(INVALID)?)?;
    let path = Path::new(ticket["path"].as_str().ok_or(INVALID)?);
    inspect(path)
}

pub fn read(selection: &Value) -> Result<(String, Vec<u8>)> {
    let path = Path::new(selection["path"].as_str().ok_or(INVALID)?);
    let validate = |file: &File| {
        if &opened(path, file)? != selection {
            return Err(CHANGED);
        }
        Ok(())
    };
    if &inspect(path).map_err(|_| CHANGED)? != selection {
        return Err(CHANGED);
    }
    #[cfg(unix)]
    let mut file = File::open(path).map_err(|_| CHANGED)?;
    #[cfg(windows)]
    let mut file = crate::windows::open_regular(path).map_err(|_| CHANGED)?;
    validate(&file)?;
    let mut data = Vec::new();
    (&mut file)
        .take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(|_| CHANGED)?;
    validate(&file)?;
    if selection["bytes"] != data.len() {
        return Err(CHANGED);
    }
    Ok((selection["name"].as_str().ok_or(INVALID)?.to_owned(), data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recheck_before_upload() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).map_err(|_| INVALID)?;
        let file = dir.join("A photo.png");
        fs::write(&file, b"hello").map_err(|_| INVALID)?;
        let meta = inspect(&file)?;
        assert_eq!(read(&meta)?.1, b"hello");
        fs::write(&file, b"a changed photo").map_err(|_| INVALID)?;
        assert!(read(&meta).is_err());
        fs::write(&file, b"hello").map_err(|_| INVALID)?;
        let meta = inspect(&file)?;
        fs::rename(&file, dir.join("old")).map_err(|_| INVALID)?;
        fs::write(&file, b"world").map_err(|_| INVALID)?;
        assert!(read(&meta).is_err());
        let link = dir.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&file, &link).map_err(|_| INVALID)?;
        #[cfg(windows)]
        fs::hard_link(&file, &link).map_err(|_| INVALID)?;
        assert!(inspect(&link).is_err());
        fs::remove_dir_all(dir).map_err(|_| INVALID)
    }
}
