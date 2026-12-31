// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The file picker supplies the path. Check the same file again on Send.
use crate::{Result, draft};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
};

const INVALID: &str = "Choose a regular file up to 64 MiB.";
const CHANGED: &str = "The file changed. Attach it again.";
const MAX: u64 = 64 * 1024 * 1024;

pub(crate) fn describe(path: &Path, meta: &fs::Metadata) -> Result<Value> {
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    if !path.is_absolute()
        || name.chars().any(char::is_control)
        || !meta.is_file()
        || !(1..=MAX).contains(&meta.len())
    {
        return Err(INVALID);
    }
    let stamp = format!(
        "{}:{}:{}:{}:{}",
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.ctime(),
        meta.ctime_nsec()
    );
    Ok(json!({"name":name,"path":path,"bytes":meta.len(),"stamp":stamp}))
}

pub fn pick(id: Option<&str>) -> Result<Value> {
    let ticket = draft::take_body(id.ok_or(INVALID)?)?;
    let path = Path::new(ticket["path"].as_str().ok_or(INVALID)?);
    describe(path, &fs::symlink_metadata(path).map_err(|_| INVALID)?)
}

pub fn read(selection: &Value) -> Result<(String, Vec<u8>)> {
    let path = Path::new(selection["path"].as_str().ok_or(INVALID)?);
    let validate = |meta| {
        if &describe(path, &meta)? != selection {
            return Err(CHANGED);
        }
        Ok(())
    };
    validate(fs::symlink_metadata(path).map_err(|_| CHANGED)?)?;
    let mut file = File::open(path).map_err(|_| CHANGED)?;
    validate(file.metadata().map_err(|_| CHANGED)?)?;
    let mut data = Vec::new();
    (&mut file)
        .take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(|_| CHANGED)?;
    validate(file.metadata().map_err(|_| CHANGED)?)?;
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
        let meta = describe(&file, &fs::metadata(&file).map_err(|_| INVALID)?)?;
        assert_eq!(read(&meta)?.1, b"hello");
        fs::write(&file, b"different").map_err(|_| INVALID)?;
        assert!(read(&meta).is_err());
        let link = dir.join("link");
        std::os::unix::fs::symlink(&file, &link).map_err(|_| INVALID)?;
        assert!(describe(&link, &fs::symlink_metadata(&link).map_err(|_| INVALID)?).is_err());
        fs::remove_dir_all(dir).map_err(|_| INVALID)
    }
}
