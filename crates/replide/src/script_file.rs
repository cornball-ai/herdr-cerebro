// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Remote counterpart to Herdr's local writeTextFile. Core's file.write
//! unconditionally replaces its target. Check the snapshot on the target host.
use cerebro_core::{
    Result, draft,
    process::{pipe, sha256},
};
use serde_json::{Value, json};
use std::process::Command;

const UNKNOWN: &str = "Save unconfirmed. Check the remote file before retrying.";
const UNAVAILABLE: &str = "Remote file missing, read-only or a link. Use Save As.";
const FOLDER: &str = "Can't create a file in that remote folder. Choose another folder.";
const CHANGED: &str = "File changed on disk. Reopen it or use Save As to keep your edits.";

// All variable data is positional or piped. Stage in the destination directory
// and verify the complete stream before committing, including on a disconnect.
const WRITE: &str = r#"
set -eu
umask 077
dest=$1
old=$2
new=$3
changed() { echo changed; exit 0; }
hash_file() { sha256sum < "$1" | cut -d ' ' -f 1; }
dir=${dest%/*}
tmp=$(mktemp "$dir/.cerebro-script.XXXXXXXX") || { echo folder; exit 0; }
trap 'rm -f -- "$tmp"' EXIT
cat > "$tmp"
[ "$(hash_file "$tmp")" = "$new" ] || exit 1
if [ "$old" = new ]; then
    ln -T -- "$tmp" "$dest" || changed
else
    [ ! -L "$dest" ] && [ -f "$dest" ] && [ -w "$dest" ] &&
        [ "$(stat -c %h -- "$dest")" = 1 ] || { echo unavailable; exit 0; }
    [ "$(hash_file "$dest")" = "$old" ] || changed
    chmod --reference="$dest" -- "$tmp"
    mv -T -- "$tmp" "$dest"
fi
echo saved
"#;

fn store(mut command: Command, path: &str, old: Option<&[u8]>, new: &[u8]) -> Result<()> {
    let expected = old.map(sha256).transpose()?.unwrap_or_else(|| "new".into());
    command.args(["sh", "-c", WRITE, "script", path, &expected, &sha256(new)?]);
    match pipe(command, new).as_deref() {
        Ok(b"saved\n") => Ok(()),
        Ok(b"changed\n") => Err(CHANGED),
        Ok(b"unavailable\n") => Err(UNAVAILABLE),
        Ok(b"folder\n") => Err(FOLDER),
        _ => Err(UNKNOWN),
    }
}

pub(super) fn save(args: &[String]) -> Result<Value> {
    let [machine, path, ticket, original] = args else {
        return Err("Missing file details.");
    };
    if machine.is_empty()
        || machine.starts_with('-')
        || machine.contains('/')
        || machine.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Choose a remote machine.");
    }
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return Err("Choose an absolute file path on this machine.");
    }
    let new = draft::take_script(ticket)?;
    let old = (original != "new")
        .then(|| draft::take_script(original))
        .transpose()?;
    let mut command = Command::new("hc");
    command.args(["exec", "--stdin", "--on", machine, "--timeout", "25", "--"]);
    store(command, path, old.as_deref(), &new)?;
    Ok(json!({"saved":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn remote_destination_requires_a_machine_name() {
        for host in ["", "-x", "peer/t1", "a b", "a\nb"] {
            let args = [host, "/x", "ticket", "new"].map(String::from);
            assert_eq!(save(&args), Err("Choose a remote machine."));
        }
    }

    #[test]
    fn save_requires_the_original_snapshot_and_preserves_mode() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = dir.join("a file; $HOME 'x'.R");
        let run = |old, data| {
            store(
                Command::new("env"),
                path.to_str().ok_or(UNKNOWN)?,
                old,
                data,
            )
        };
        fs::create_dir(&dir).map_err(|_| UNKNOWN)?;
        run(None, b"")?;
        assert_eq!(run(None, b"other"), Err(CHANGED));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).map_err(|_| UNKNOWN)?;
        run(Some(b""), b"x <- 1\r\n")?;
        let link = dir.join("linked");
        fs::hard_link(&path, &link).map_err(|_| UNKNOWN)?;
        assert_eq!(run(Some(b"x <- 1\r\n"), b"other"), Err(UNAVAILABLE));
        fs::remove_file(link).map_err(|_| UNKNOWN)?;
        assert_eq!(run(Some(b"stale"), b"other"), Err(CHANGED));
        assert_eq!(fs::read(&path).map_err(|_| UNKNOWN)?, b"x <- 1\r\n");
        assert_eq!(
            fs::metadata(&path)
                .map_err(|_| UNKNOWN)?
                .permissions()
                .mode()
                & 0o777,
            0o750
        );
        fs::remove_file(&path).map_err(|_| UNKNOWN)?;
        assert_eq!(run(Some(b"x <- 1\r\n"), b"other"), Err(UNAVAILABLE));
        symlink("/dev/null", &path).map_err(|_| UNKNOWN)?;
        assert_eq!(run(Some(b""), b"other"), Err(UNAVAILABLE));
        fs::remove_file(path).map_err(|_| UNKNOWN)?;
        fs::remove_dir(dir).map_err(|_| UNKNOWN)
    }
}
