//! Sources and validated first-message routes for the workspace composer.
use crate::ui::native::{helper_command, valid_alias};
use crate::{
    NativeSession,
    saved_chats::{self, SavedChat},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Default)]
pub(super) struct Options {
    pub models: Vec<(String, String)>,
    pub folders: Vec<(String, String)>,
    pub runtimes: Vec<String>,
    pub default_model: Option<String>,
}

#[derive(Clone)]
pub(super) struct Agent {
    pub id: String,
    pub label: String,
    pub choices: Options,
}

fn atom(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control() || c.is_whitespace()))
}
fn entries(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn json_file(p: PathBuf) -> Value {
    std::fs::read(p)
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default()
}

pub(super) fn share_title(helper: &Path, owner: &str) -> bool {
    helper.parent().and_then(Path::parent).is_some_and(|r| {
        let cfg = json_file(r.join("agents.json"));
        !owner.is_empty() && cfg["room_titles_for"] == owner
    })
}
pub(super) fn title(prompt: &str) -> String {
    let first = prompt
        .lines()
        .find(|s| !s.trim().is_empty())
        .unwrap_or("")
        .trim();
    let subject = ["Can you ", "Could you ", "Please ", "/image "]
        .iter()
        .find_map(|prefix| first.strip_prefix(prefix))
        .unwrap_or(first);
    let words = subject
        .split_whitespace()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    let title = words
        .trim_end_matches(['.', '?', '!'])
        .chars()
        .filter(|c| !c.is_control())
        .take(55)
        .collect::<String>();
    if title.is_empty() {
        "New conversation".into()
    } else {
        title
    }
}

pub(super) fn image_agent(helper: &Path, owner: &str) -> Option<String> {
    let catalog = json_file(
        helper
            .parent()?
            .parent()?
            .parent()?
            .join("agent-catalog.json"),
    );
    generator(&catalog, owner)
}

fn generator(catalog: &Value, owner: &str) -> Option<String> {
    let server = owner.split_once(':')?.1;
    catalog
        .as_object()?
        .iter()
        .find(|(id, bot)| {
            id.starts_with('@')
                && id.split_once(':').is_some_and(|(_, s)| s == server)
                && entries(&bot["commands"])
                    .filter_map(Value::as_str)
                    .any(|name| name.split_whitespace().next() == Some("image"))
        })
        .map(|(id, _)| id.to_owned())
}

#[test]
fn avatar_draft_requires_a_matching_image_command_on_the_account_server() {
    let catalog = serde_json::json!({
        "@a:elsewhere":{"commands":["image {prompt}"]},
        "@b:example.org":{"commands":["images"]},
        "@c:example.org":{"commands":["image {prompt}"]}
    });
    assert_eq!(
        generator(&catalog, "@you:example.org").as_deref(),
        Some("@c:example.org")
    );
    assert_eq!(generator(&catalog, "@you:unconfigured"), None);
}

pub(super) fn catalog(helper: &Path, preview: bool) -> (Vec<Agent>, String) {
    let mut agents = Vec::new();
    let root = helper.parent().and_then(Path::parent);
    let cfg = root
        .map(|r| json_file(r.join("agents.json")))
        .unwrap_or_default();
    let installed = root
        .and_then(Path::parent)
        .map(|r| json_file(r.join("agent-catalog.json")))
        .unwrap_or_default();
    let default = std::env::var("TWAYBLADE_START_BOT")
        .ok()
        .filter(|s| s.starts_with('@'))
        .or_else(|| atom(&cfg["default"]).map(str::to_owned))
        .or_else(|| preview.then(|| "@tiny:example.org".into()))
        .unwrap_or_default();
    for id in std::iter::once(default.as_str())
        .chain(entries(&cfg["bots"]).filter_map(atom))
        .chain(
            installed
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str)),
        )
    {
        if !id.starts_with('@') || !id.contains(':') || agents.iter().any(|a: &Agent| a.id == id) {
            continue;
        }
        let row = &installed[id];
        let local = id[1..].split(':').next().unwrap_or("");
        let mut chars = local.chars();
        let label = match local {
            "lilcasey" => "LilCasey".to_owned(),
            _ => chars
                .next()
                .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default(),
        };
        let mut choices = Options::default();
        if row["first_prompt_model"] == true {
            choices.default_model = atom(&row["default"]["model"]).map(str::to_owned);
            for m in entries(&row["choices"]) {
                if let (Some(model), Some(provider)) = (atom(&m["model"]), atom(&m["provider"])) {
                    choices.models.push((
                        format!("{model} {provider}"),
                        format!("{model} · {provider}"),
                    ));
                }
            }
        }
        agents.push(Agent {
            id: id.to_owned(),
            label,
            choices,
        });
    }
    for (id, name) in [
        ("codex", "Codex"),
        ("claude", "Claude"),
        ("corteza", "Corteza"),
    ] {
        agents.push(Agent {
            id: id.into(),
            label: name.into(),
            choices: Options::default(),
        });
    }
    (agents, default)
}

pub(super) fn bridge_options(bots: &Value, owner: &str) -> Vec<Agent> {
    entries(&bots["bots"])
        .filter_map(|b| {
            let id = atom(&b["user_id"])?;
            if !id.starts_with('@')
                || !id.contains(':')
                || id == owner
                || !entries(&b["invites_from"]).any(|a| a == owner)
            {
                return None;
            }
            let choices = Options {
                models: entries(&b["models"])
                    .filter_map(|v| {
                        Some((atom(&v["id"])?.to_owned(), v["name"].as_str()?.to_owned()))
                    })
                    .collect(),
                folders: entries(&b["workspaces"])
                    .filter_map(|v| {
                        let p = v["path"].as_str()?.strip_prefix('/')?;
                        (!p.chars().any(char::is_control))
                            .then(|| (format!("/{p}"), v["name"].as_str().unwrap_or(p).to_owned()))
                    })
                    .collect(),
                runtimes: entries(&b["runtimes"])
                    .filter_map(atom)
                    .filter(|k| {
                        k.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    })
                    .map(str::to_owned)
                    .collect(),
                default_model: atom(&b["default_model"]).map(str::to_owned),
            };
            let name = atom(&b["name"]).unwrap_or(id).to_owned();
            Some(Agent {
                id: id.to_owned(),
                label: format!("{name} · Matrix"),
                choices,
            })
        })
        .collect()
}

pub(super) fn bridge(owner: &str, machine: Option<&str>) -> Vec<Agent> {
    if owner.is_empty() {
        return vec![];
    }
    let mut cmd = if let Some(host) = machine {
        if !valid_alias(host) {
            return vec![];
        }
        let mut ssh = Command::new("ssh");
        ssh.args([
            "-T",
            "-oBatchMode=yes",
            "-oConnectTimeout=7",
            "-oStrictHostKeyChecking=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "--",
            host,
            "exec \"$HOME/.local/bin/cerebelo-bridge\" bridge bots",
        ]);
        ssh
    } else {
        let Some(home) = std::env::var_os("HOME") else {
            return vec![];
        };
        let mut cmd = Command::new(PathBuf::from(home).join(".local/bin/cerebelo-bridge"));
        cmd.args(["bridge", "bots"]);
        cmd
    };
    cmd.output()
        .ok()
        .filter(|v| v.status.success())
        .and_then(|v| serde_json::from_slice(&v.stdout).ok())
        .map(|data| bridge_options(&data, owner))
        .unwrap_or_default()
}

pub(super) fn codex_options(helper: &Path, machine: Option<&str>) -> Options {
    let Some(data) = helper_command(helper, machine, &["codex-models"])
        .ok()
        .and_then(|mut c| c.output().ok())
        .filter(|v| v.status.success())
        .and_then(|v| serde_json::from_slice::<Value>(&v.stdout).ok())
        .filter(|d| d["version"] == 1)
    else {
        return Options::default();
    };
    let choices = |key: &str| {
        entries(&data[key])
            .filter_map(|v| Some((atom(&v["id"])?.to_owned(), v["label"].as_str()?.to_owned())))
            .collect::<Vec<_>>()
    };
    let folders = choices("workspaces");
    let mut runtimes = vec!["host".into()];
    if !folders.is_empty() {
        runtimes.push("container".into());
    }
    Options {
        models: choices("models"),
        folders,
        runtimes,
        default_model: atom(&data["default_model"]).map(str::to_owned),
    }
}

pub(super) fn opening(
    options: &Options,
    runtime: usize,
    folder: usize,
    model: usize,
    text: &str,
) -> (String, Option<String>) {
    let mut prompt = String::new();
    if runtime > 0
        && let Some(r) = options.runtimes.get(runtime)
    {
        prompt.push_str(&format!("/runtime {r}\n"));
    }
    if folder > 0
        && let Some((dir, _)) = options.folders.get(folder)
    {
        prompt.push_str(&format!("/cd {dir}\n"));
    }
    let mut field = None;
    if let Some((m, _)) = model.checked_sub(1).and_then(|i| options.models.get(i)) {
        if options.runtimes.is_empty() {
            field = Some(format!("/model {m}"));
        } else {
            prompt.push_str(&format!("/model {m}\n"));
        }
    }
    (prompt + text, field)
}

pub(super) fn start_codex(
    helper: PathBuf,
    machine: Option<String>,
    request: &str,
    text: &str,
    model: Option<String>,
    folder: Option<String>,
) -> Result<NativeSession, String> {
    let mut session = NativeSession {
        id: String::new(),
        native_id: String::new(),
        provider: "codex".into(),
        title: "Codex".into(),
        helper,
        machine,
    };
    let mut args = json!({"text":text});
    if let Some(model) = model {
        args["model"] = json!(model);
    }
    let operation = if let Some(folder) = folder {
        args["workspace"] = json!(folder);
        "new-managed-codex"
    } else {
        "new-codex"
    };
    let mut data = session.call(&[operation, request], Some(&args))?;
    for _ in 0..45 {
        if data["request"] != request || data["version"] != 1 {
            return Err("The host returned a different request. Check Find conversations.".into());
        }
        if data["status"] != "pending" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(650));
        data = session.call(&[operation, request], Some(&args))?;
    }
    if data["status"] != "ready"
        || data["session"]["kind"] != "codex"
        || data["request"] != request
        || data["version"] != 1
    {
        return Err(format!(
            "Codex did not confirm the chat ({}). Check Find conversations before retrying.",
            atom(&data["status"]).unwrap_or("unknown")
        ));
    }
    let row = &data["session"];
    session.id = atom(&row["id"]).unwrap_or("").into();
    if session.id.len() != 64 || !session.id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid session address.".into());
    }
    session.native_id = atom(&row["native_id"])
        .map(str::to_owned)
        .or_else(|| {
            let history = session.call(&["history", &session.id], None).ok()?;
            atom(&history["native_id"]).map(str::to_owned)
        })
        .ok_or(
            "Codex started but the host hasn't returned the thread. Check Find conversations.",
        )?;
    session.title = title(text);
    if !session.valid() {
        return Err("Invalid Codex session.".into());
    }
    let path = saved_chats::path().ok_or("Missing local profile.")?;
    saved_chats::put(
        &path,
        SavedChat::remember(&session, None, Some(jiff::Timestamp::now().as_millisecond())),
    )
    .map_err(|e| format!("Codex started but the local chat list could not be saved. {e}"))?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_titles() {
        assert_eq!(
            title("Please check tab labels?\nOther notes"),
            "check tab labels"
        );
        assert_eq!(
            title("one two three four five six seven"),
            "one two three four five six"
        );
        let o = Options {
            models: vec![("example provider".into(), "Example".into())],
            ..Default::default()
        };
        assert_eq!(opening(&o, 0, 0, 0, "hi"), ("hi".into(), None));
        assert_eq!(
            opening(&o, 0, 0, 1, "hi"),
            ("hi".into(), Some("/model example provider".into()))
        );
    }
    #[test]
    fn only_owner_routes_and_offered_overrides() {
        let data = json!({"bots":[{"user_id":"@bot:example.org","invites_from":["@reader:example.org"],
            "runtimes":["host","container","bad\ninput"],"workspaces":[{"name":"Home","path":"/home"},{"name":"Demo","path":"/demo"}],
            "models":[{"name":"Test","id":"test"}]}]});
        assert!(bridge_options(&data, "@unknown:example.org").is_empty());
        let a = bridge_options(&data, "@reader:example.org").pop().unwrap();
        assert_eq!(
            opening(&a.choices, 0, 0, 0, "Hello"),
            ("Hello".into(), None)
        );
        assert_eq!(
            opening(&a.choices, 1, 1, 1, "Hello"),
            (
                "/runtime container\n/cd /demo\n/model test\nHello".into(),
                None
            )
        );
        assert_eq!(
            opening(&a.choices, 2, 2, 2, "Hello"),
            ("Hello".into(), None)
        );
    }
}
