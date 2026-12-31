// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Save explicitly requested documents without trusting a sender's path.
use crate::Result;
use directories::UserDirs;
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const SAVE: &str = "Could not save this file in Downloads.";
const CHANGED: &str = "The saved file changed. Download it again.";

#[cfg(any(windows, test))]
fn device_name(label: &str) -> bool {
    let stem = label
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    stem.strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub fn name(raw: &str, pdf: bool) -> String {
    let mut label = String::new();
    for c in raw.trim().trim_start_matches('.').chars() {
        if label.len() + c.len_utf8() > 190 {
            break;
        }
        if c.is_alphanumeric() || " ._()-+".contains(c) {
            label.push(c);
        } else {
            label.push('_');
        }
    }
    let mut label = label.trim_matches([' ', '.']).to_owned();
    if label.is_empty() {
        label.push_str("Attachment");
    }
    #[cfg(windows)]
    if device_name(&label) {
        label.insert(0, '_');
    }
    if pdf && !label.to_ascii_lowercase().ends_with(".pdf") {
        label.push_str(".pdf");
    }
    label
}

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(unix)]
fn stamp(meta: &fs::Metadata) -> (u64, u64, i64, i64) {
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

pub struct Saved {
    path: PathBuf,
    pub name: String,
    pub pdf: bool,
    #[cfg(unix)]
    stamp: (u64, u64, i64, i64),
    #[cfg(windows)]
    stamp: String,
}

impl Saved {
    pub fn download(label: &str, data: &[u8]) -> Result<Self> {
        let dirs = UserDirs::new().ok_or(SAVE)?;
        let dir = dirs
            .download_dir()
            .filter(|d| d.is_absolute())
            .map(Path::to_owned)
            .unwrap_or_else(|| dirs.home_dir().join("Downloads"));
        crate::ensure(&dir)?;
        Self::save(&dir, label, data)
    }

    fn save(dir: &Path, label: &str, data: &[u8]) -> Result<Self> {
        #[cfg(windows)]
        cerebro_core::windows::directory(dir).map_err(|_| SAVE)?;
        let label = name(label, false);
        let (stem, suffix) = label
            .rfind('.')
            .map(|i| label.split_at(i))
            .unwrap_or((&label, ""));
        for i in 0..1000 {
            let filename = if i == 0 {
                label.clone()
            } else {
                format!("{stem} ({i}){suffix}")
            };
            let path = dir.join(&filename);
            let mut options = File::options();
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = match options.write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(SAVE),
            };
            if file.write_all(data).and_then(|_| file.sync_all()).is_err() {
                let _ = fs::remove_file(&path);
                return Err(SAVE);
            }
            // Windows finalizes the write timestamp when the writer closes.
            // Retain the same file via a second handle during that transition.
            #[cfg(windows)]
            let stamp = {
                let reader = cerebro_core::windows::open_regular(&path)?;
                if cerebro_core::windows::identity(&reader)?
                    != cerebro_core::windows::identity(&file)?
                {
                    return Err(CHANGED);
                }
                drop(file);
                cerebro_core::windows::identity(&reader)?
            };
            return Ok(Self {
                path,
                name: filename,
                pdf: suffix.eq_ignore_ascii_case(".pdf") && data.starts_with(b"%PDF-"),
                #[cfg(unix)]
                stamp: stamp(&file.metadata().map_err(|_| SAVE)?),
                #[cfg(windows)]
                stamp,
            });
        }
        Err(SAVE)
    }

    pub fn intact(&self) -> bool {
        #[cfg(windows)]
        return cerebro_core::windows::open_regular(&self.path)
            .and_then(|file| cerebro_core::windows::identity(&file))
            .is_ok_and(|id| id == self.stamp);
        #[cfg(unix)]
        fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && stamp(&m) == self.stamp)
    }

    pub fn open(&self) -> Result<()> {
        if !self.intact() {
            return Err(CHANGED);
        }
        // Never launch arbitrary files or executable attachment types.
        let target = if self.pdf {
            &self.path
        } else {
            self.path.parent().ok_or(SAVE)?
        };
        crate::desktop_open(target.as_os_str()).map_err(|_| "Open the saved file from Downloads.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_device_names_are_reserved_even_with_extensions() {
        for label in ["Prn", "LPT1.pdf", "NUL .txt", "COM².tar.gz", "con.txt"] {
            assert!(device_name(label));
        }
        for label in ["report.pdf", "COM10", "computer", "LPT1_data"] {
            assert!(!device_name(label));
        }
    }
    #[test]
    fn private_download_keeps_the_original_and_rejects_replacements() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        crate::ensure(&dir)?;
        let first = Saved::save(&dir, "report.pdf", b"%PDF-1.7")?;
        let next = Saved::save(&dir, "report.pdf", b"not pdf")?;
        assert!(first.intact() && first.pdf);
        assert!(!next.pdf);
        assert_eq!(next.name, "report (1).pdf");
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&first.path).map_err(|_| SAVE)?.mode() & 0o077,
            0
        );
        assert_eq!(fs::read(&first.path).map_err(|_| SAVE)?, b"%PDF-1.7");
        fs::remove_file(&first.path).map_err(|_| SAVE)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&next.path, &first.path).map_err(|_| SAVE)?;
        #[cfg(windows)]
        fs::hard_link(&next.path, &first.path).map_err(|_| SAVE)?;
        assert!(!first.intact());
        assert!(first.open().is_err());
        fs::remove_dir_all(dir).map_err(|_| SAVE)
    }

    #[test]
    fn untrusted_names_cannot_choose_a_path_or_hide_an_extension() {
        let label = name("../x\\file\u{202e}exe.desktop", true);
        assert!(label.ends_with(".desktop.pdf"));
        assert!(!label.contains(['/', '\\', '\u{202e}']));
        assert!(!label.starts_with('.'));
        assert_eq!(name("...", true), "Attachment.pdf");
        assert!(name(&"🥳".repeat(300), true).len() < 210);
    }
}
