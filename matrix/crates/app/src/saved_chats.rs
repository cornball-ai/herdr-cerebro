//! Personal workspace references. Message bodies and executable paths stay out of the index.
use crate::NativeSession;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedRoom {
    pub owner: String,
    pub room: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedChat {
    pub id: String,
    pub native_id: String,
    pub provider: String,
    pub title: String,
    pub machine: Option<String>,
    pub last_opened: i64,
    pub shared: Option<SharedRoom>,
    #[serde(default)]
    pub follow_mirror: bool,
    #[serde(default)]
    pub last_message_ms: Option<i64>,
}
impl SavedChat {
    pub fn remember(
        s: &NativeSession,
        shared: Option<SharedRoom>,
        last_message_ms: Option<i64>,
    ) -> Self {
        Self {
            id: s.id.clone(),
            native_id: s.native_id.clone(),
            provider: s.provider.clone(),
            title: s.title.clone(),
            machine: s.machine.clone(),
            last_opened: jiff::Timestamp::now().as_millisecond(),
            shared,
            follow_mirror: true,
            last_message_ms,
        }
    }
    pub fn session(&self, helper: &Path) -> Option<NativeSession> {
        let s = NativeSession {
            id: self.id.clone(),
            native_id: self.native_id.clone(),
            provider: self.provider.clone(),
            title: self.title.clone(),
            machine: self.machine.clone(),
            helper: helper.into(),
        };
        s.valid().then_some(s)
    }
}
pub fn path() -> Option<PathBuf> {
    Some(crate::preferences::Preferences::path()?.with_file_name("opened-conversations.json"))
}
pub fn read(path: &Path) -> io::Result<Vec<SavedChat>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut bytes = vec![];
    file.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(io::Error::other("Conversation list is too large"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}
pub fn put(path: &Path, mut chat: SavedChat) -> io::Result<Vec<SavedChat>> {
    update(path, |rows| {
        if let Some(old) = rows
            .iter()
            .find(|r| r.id == chat.id && r.machine == chat.machine)
        {
            chat.last_message_ms = chat.last_message_ms.max(old.last_message_ms);
            if chat.shared.is_none() {
                chat.shared = old.shared.clone();
            }
        }
        rows.retain(|r| r.id != chat.id || r.machine != chat.machine);
        rows.insert(0, chat);
        true
    })
}

pub fn link(path: &Path, session: &NativeSession, shared: &SharedRoom) -> io::Result<()> {
    update(path, |rows| {
        let Some(row) = rows.iter_mut().find(|r| {
            r.follow_mirror
                && r.id == session.id
                && r.machine == session.machine
                && r.provider == session.provider
                && r.native_id == session.native_id
        }) else {
            return false;
        };
        if row.shared.as_ref() == Some(shared) {
            return false;
        }
        row.shared = Some(shared.clone());
        true
    })
    .map(|_| ())
}

pub fn remove(path: &Path, session: &NativeSession) -> io::Result<Vec<SavedChat>> {
    update(path, |rows| {
        let before = rows.len();
        rows.retain(|r| {
            r.id != session.id || r.machine != session.machine || r.provider != session.provider
        });
        before != rows.len()
    })
}

fn update(
    path: &Path,
    change: impl FnOnce(&mut Vec<SavedChat>) -> bool,
) -> io::Result<Vec<SavedChat>> {
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| io::Error::other("Missing profile"))?,
    )?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut rows = read(path)?;
    if !change(&mut rows) {
        return Ok(rows);
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let save = || -> io::Result<()> {
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        output.write_all(&serde_json::to_vec(&rows)?)?;
        output.sync_all()?;
        fs::rename(&tmp, path)
    };
    let result = save();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|_| rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_one_row_per_host_and_retains_the_message_time() {
        let dir = std::env::temp_dir().join(format!("cerebro-owned-index-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("opened.json");
        let mut session = NativeSession {
            id: "a".repeat(64),
            native_id: "native-id".into(),
            machine: None,
            helper: "/opt/cerebelo".into(),
            provider: "claude".into(),
            title: "Notes".into(),
        };
        put(&path, SavedChat::remember(&session, None, Some(14))).unwrap();
        put(&path, SavedChat::remember(&session, None, None)).unwrap();
        session.machine = Some("other".into());
        put(&path, SavedChat::remember(&session, None, Some(3))).unwrap();
        let index = read(&path).unwrap();
        assert_eq!(index.len(), 2);
        let shared = SharedRoom {
            owner: "@user:example.org".into(),
            room: "!paired:example.org".into(),
        };
        link(&path, &session, &shared).unwrap();
        assert_eq!(
            read(&path).unwrap()[0].shared.as_ref().unwrap().room,
            shared.room
        );
        assert!(read(&path).unwrap()[1].shared.is_none());
        update(&path, |rows| {
            rows[0].follow_mirror = false;
            rows[0].shared = None;
            true
        })
        .unwrap();
        link(&path, &session, &shared).unwrap();
        assert!(
            read(&path).unwrap()[0].shared.is_none(),
            "old rows aren't automatically paired"
        );
        assert_eq!(index[1].last_message_ms, Some(14));
        assert_eq!(
            index[0].session(Path::new("/new/helper")).unwrap().machine,
            session.machine
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("/opt/cerebelo"));
        let kept = remove(&path, &session).unwrap();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].machine.is_none());
        assert_eq!(read(&path).unwrap().len(), 1);
        fs::write(&path, "damaged").unwrap();
        assert!(put(&path, SavedChat::remember(&session, None, None)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "damaged");
        fs::remove_dir_all(dir).unwrap();
    }
}
