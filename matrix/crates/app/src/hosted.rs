use gpui_kit::{AnyView, App, FocusHandle, Window};
use serde::Deserialize;
use serde_json::Value;
use std::rc::Rc;

/// Locally selected conversation. Never construct a binding from Matrix event content.
#[derive(Clone, Deserialize)]
pub struct RoomBinding {
    pub owner: String,
    pub device: String,
    pub room: String,
    pub root: Option<String>,
}

impl RoomBinding {
    fn matches(&self, route: &Value, device: Option<&str>) -> bool {
        !self.device.is_empty()
            && device == Some(&self.device)
            && route["owner"].as_str() == Some(&self.owner)
            && route["room"].as_str() == Some(&self.room)
            && route["root"].as_str() == self.root.as_deref()
            && route["encrypted"] == true
    }
}

pub type TerminalFactory = Rc<dyn Fn(&mut Window, &mut App) -> (AnyView, FocusHandle)>;
#[derive(Clone)]
pub(crate) struct WorkspaceRow {
    pub row: twayblade_core::rooms::RoomSummary,
    pub shared: Option<(String, String)>,
    pub open: Rc<dyn Fn(&mut Window, &mut App) -> (AnyView, Option<FocusHandle>)>,
}

pub(crate) struct Host {
    binding: Option<(RoomBinding, TerminalFactory)>,
    instance: Option<String>,
    pub pane: Option<AnyView>,
    pub pane_focus: Option<FocusHandle>,
    pub workspace: Vec<WorkspaceRow>,
    pub workspace_sidebar: bool,
    pub selected_workspace: Option<(String, AnyView)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binding_is_specific_to_an_encrypted_room_device_and_optional_thread() {
        let binding = RoomBinding {
            owner: "@one:example.org".into(),
            device: "MYDEVICE".into(),
            room: "!a:example.org".into(),
            root: None,
        };
        let route = json!({"owner":"@one:example.org","room":"!a:example.org",
            "encrypted":true,"root":null,"instance":"3"});
        assert!(binding.matches(&route, Some("MYDEVICE")));
        assert!(!binding.matches(&route, Some("OTHER")));
        assert!(!binding.matches(&route, None));
        for (name, value) in [
            ("owner", json!("@two:example.org")),
            ("room", json!("!b:example.org")),
            ("root", json!("$thread")),
            ("encrypted", json!(false)),
        ] {
            let mut other = route.clone();
            other[name] = value;
            assert!(!binding.matches(&other, Some("MYDEVICE")));
        }
    }
}

impl Host {
    pub fn new(binding: Option<(RoomBinding, TerminalFactory)>) -> Self {
        Self {
            binding,
            instance: None,
            pane: None,
            pane_focus: None,
            workspace: Vec::new(),
            workspace_sidebar: false,
            selected_workspace: None,
        }
    }

    pub fn select(&mut self, route: Option<&Value>, device: Option<&str>) -> Option<bool> {
        let instance = self.binding.as_ref().and_then(|(binding, _)| {
            let route = route?;
            binding
                .matches(route, device)
                .then(|| route["instance"].as_str())?
        });
        if self.instance.as_deref() != instance {
            self.pane = None;
            self.pane_focus = None;
            self.instance = instance.map(str::to_owned);
        }
        instance.map(|_| self.pane.is_some())
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut App) {
        if self.instance.is_some()
            && let Some((_, create)) = &self.binding
        {
            let (view, focus) = create(window, cx);
            self.pane = Some(view);
            self.pane_focus = Some(focus.clone());
            focus.focus(window, cx);
        }
    }
}
