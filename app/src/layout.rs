// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Wrap the existing active tab in a Herdr layout stack. The tab tree
//! itself is untouched. Only the workspace, never the sidebar, changes view.
use crate::{Result, read_json};
use serde_json::{Value, json};
use std::path::Path;

const BAD: &str = "Could not find Herdr's active tab block. Kept the existing layout.";

fn wrap(node: &mut Value) -> bool {
    if node["id"] == "main" && node["content"]["tab"] == "active" {
        let mut tab = node.take();
        if tab["content"]["pane"].is_object() {
            tab["content"]["pane"]["lone"] = json!(false);
        }
        *node = json!({"id":"cerebro-content","type":"column","resizable":false,"children":[
            {"id":"cerebro-bar","type":"block","size":{"px":39},
                "content":{"mod":"cerebro-views","props":{}}},
            tab
        ]});
        configure(node, cfg!(feature = "matrix"), cfg!(feature = "agent-chat"));
        return true;
    }
    node.get_mut("children")
        .and_then(Value::as_array_mut)
        .is_some_and(|children| children.iter_mut().any(wrap))
}

// Keep the existing terminal block, user sizing and any custom siblings.
fn configure(node: &mut Value, matrix: bool, agent: bool) -> bool {
    if node["id"] != "cerebro-content" {
        let mut changed = false;
        if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
            for child in children {
                changed |= configure(child, matrix, agent);
            }
        }
        return changed;
    }
    let Some(parts) = node["children"].as_array_mut() else {
        return false;
    };
    if parts.len() < 2 || parts[0]["content"]["mod"] != "cerebro-views" {
        return false;
    }
    let props = &mut parts[0]["content"]["props"];
    let replide = cfg!(feature = "replide");
    let changed =
        props["matrix"] != matrix || props["agent"] != agent || props["replide"] != replide;
    props["matrix"] = json!(matrix);
    props["agent"] = json!(agent);
    props["replide"] = json!(replide);
    if agent && parts[1]["id"] == "main" && parts[1]["content"]["tab"] == "active" {
        let tab = parts[1].take();
        parts[1] = json!({"id":"cerebro-surface","type":"stack","active":"main","children":[tab,
            {"id":"chat-surface","type":"block","content":{"mod":"cerebro-agent",
                "props":{"surface":"chat-surface"}}}
        ]});
        parts.insert(
            2,
            json!({"id":"cerebro-compose","type":"block","hidden":true,
            "size":{"px":82},"content":{"mod":"cerebro-agent","props":{"dock":true}}}),
        );
        return true;
    }
    if !agent
        && parts[1]["id"] == "cerebro-surface"
        && parts[1]["children"].as_array().is_some_and(|stack| {
            stack.len() == 2
                && stack[0]["id"] == "main"
                && stack[1]["content"]["mod"] == "cerebro-agent"
        })
    {
        parts[1] = parts[1]["children"][0].take();
        if parts
            .get(2)
            .is_some_and(|p| p["id"] == "cerebro-compose" && p["content"]["mod"] == "cerebro-agent")
        {
            parts.remove(2);
        }
        return true;
    }
    changed
}

// Upgrade only the generated stack. Keep pane splits, sidebar and other local edits.
fn upgrade(node: &mut Value) -> bool {
    if node["id"] == "cerebro-content" {
        let Some(children) = node["children"].as_array_mut() else {
            return false;
        };
        if children.len() != 2
            || children[0]["content"]["mod"] != "cerebro-views"
            || children[1]["id"] != "cerebro-surface"
            || children[1]["children"][1]["id"] != "chat-surface"
            || children[1]["children"][2]
                != json!({"id":"matrix-surface","type":"block","content":{"mod":"cerebro-agent",
                    "props":{"surface":"matrix-surface"}}})
        {
            return false;
        }
        let Some(stack) = children[1]["children"].as_array_mut() else {
            return false;
        };
        if stack.len() != 3 {
            return false;
        }
        stack.pop();
        if children[1]["active"] == "matrix-surface" {
            children[1]["active"] = json!("chat-surface");
        }
        children.push(json!({"id":"cerebro-compose","type":"block","hidden":true,"size":{"px":82},"content":{"mod":"cerebro-agent","props":{"dock":true}}}));
        return true;
    }
    node.get_mut("children")
        .and_then(Value::as_array_mut)
        .is_some_and(|children| children.iter_mut().any(upgrade))
}

// Keep user replacements and all sizing, order and visibility choices.
fn brand_header(node: &mut Value) -> bool {
    if node["id"] == "tabs" && node["content"] == json!({"mod":"sheet-tabs"}) {
        node["content"] = json!({"mod":"cerebro-tabs"});
        return true;
    }
    if node["id"] == "sidebar-footer" {
        let stock = json!({"mod":"sheet-side","props":{"part":"foot"}});
        let settings = json!({"mod":"cerebro-matrix","props":{"foot":true}});
        let (from, to) = if cfg!(feature = "matrix") {
            (stock, settings)
        } else {
            (settings, stock)
        };
        if node["content"] == from {
            node["content"] = to;
            return true;
        }
    }
    if node["id"] == "sidebar-top"
        && node["content"] == json!({"mod":"sheet-side","props":{"part":"top"}})
    {
        node["content"] = json!({"mod":"cerebro-tabs","props":{"search":true}});
        return true;
    }
    let mut changed = false;
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        for child in children {
            changed |= brand_header(child);
        }
    }
    changed
}

fn recent_spaces(node: &mut Value) -> bool {
    if node["id"] == "spaces"
        && node["content"] == json!({"mod":"sheet-side","props":{"part":"spaces"}})
    {
        node["content"] = json!({"mod":"cerebro-views","props":{"recent":true}});
        return true;
    }
    node.get_mut("children")
        .and_then(Value::as_array_mut)
        .is_some_and(|children| children.iter_mut().any(recent_spaces))
}

// Reuse Herdr's agent rows. Allow the original panel to shrink to its header.
// Leave custom lists, dividers, saved sizes and other layouts intact.
fn foldable_agents(node: &mut Value) -> bool {
    if node["id"] == "agents"
        && node["content"] == json!({"mod":"sheet-side","props":{"part":"agents"}})
        && (node["min"].is_null() || node["min"] == 90)
    {
        node["min"] = json!(34);
        node["content"] = json!({"mod":"cerebro-views","props":{"agents":true}});
        return true;
    }
    node.get_mut("children")
        .and_then(Value::as_array_mut)
        .is_some_and(|children| children.iter_mut().any(foldable_agents))
}

fn list_setting(tree: &mut Value) -> bool {
    if tree["options"].is_null() {
        tree["options"] = json!({});
    }
    let Some(options) = tree["options"].as_object_mut() else {
        return false;
    };
    if options.contains_key("chat_list") {
        return false;
    }
    options.insert("chat_list".into(),json!({
        "kind":"choice", "label":"Chat list",
        "description":"Show each agent and room separately, or group them by Space.",
        "default":"conversations",
        "choices":[{"value":"conversations","label":"Conversations"},{"value":"spaces","label":"Spaces"}]
    }));
    true
}

#[cfg_attr(windows, allow(dead_code))] // Only the managed launcher upgrades an existing layout.
pub fn prepare(home: &Path) -> Result<Option<Value>> {
    let out = home.join("layouts/cerebro.json");
    if out.try_exists().map_err(|_| BAD)? {
        let mut tree: Value = read_json(&out)?;
        let mut upgraded = upgrade(&mut tree);
        upgraded |= configure(
            &mut tree,
            cfg!(feature = "matrix"),
            cfg!(feature = "agent-chat"),
        );
        let spaces = recent_spaces(&mut tree);
        let agents = foldable_agents(&mut tree);
        let options = list_setting(&mut tree);
        let header = brand_header(&mut tree);
        if !header && !spaces && !agents && !upgraded && !options {
            return Ok(None);
        }
        return Ok(Some(tree));
    }
    from_main(read_json(&home.join("layouts/main.json"))?).map(Some)
}

pub fn from_main(mut tree: Value) -> Result<Value> {
    if !wrap(&mut tree) {
        return Err(BAD);
    }
    brand_header(&mut tree);
    recent_spaces(&mut tree);
    foldable_agents(&mut tree);
    list_setting(&mut tree);
    tree["title"] = json!("Cerebro");
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_custom_tabs_and_search() {
        let mut tree = json!({"children":[
            {"id":"sidebar-top","content":{"mod":"sheet-side","props":{"part":"top"}}},
            {"id":"tabs","content":{"mod":"sheet-tabs"}},
            {"id":"tabs","content":{"mod":"custom"}}
        ]});
        assert!(brand_header(&mut tree));
        assert_eq!(tree["children"][0]["content"]["props"]["search"], true);
        assert_eq!(tree["children"][1]["content"]["mod"], "cerebro-tabs");
        assert_eq!(tree["children"][2]["content"]["mod"], "custom");
        assert!(!brand_header(&mut tree));
    }
    #[test]
    #[cfg(feature = "matrix")]
    fn matrix_settings_keep_custom_footers() {
        let mut tree = json!({"id":"sidebar-footer","content":{"mod":"custom"}});
        assert!(!brand_header(&mut tree));
        tree["content"] = json!({"mod":"sheet-side","props":{"part":"foot"}});
        assert!(brand_header(&mut tree));
        assert_eq!(tree["content"]["mod"], "cerebro-matrix");
        assert!(!brand_header(&mut tree));
    }
    #[test]
    fn sidebar_changes_only_the_shipped_list() {
        let mut tree = json!({"children":[
            {"id":"spaces","content":{"mod":"custom"}},
            {"id":"spaces","content":{"mod":"sheet-side","props":{"part":"spaces"}}},
            {"id":"agents","content":{"mod":"sheet-side","props":{"part":"agents"}}}
        ]});
        assert!(recent_spaces(&mut tree));
        assert_eq!(tree["children"][0]["content"]["mod"], "custom");
        assert_eq!(tree["children"][1]["content"]["props"]["recent"], true);
        assert_eq!(tree["children"][2]["content"]["mod"], "sheet-side");
        assert!(!recent_spaces(&mut tree));
    }
    #[test]
    fn change_only_stock_agent_panel_and_keep_its_split() {
        let mut tree = json!({"children":[
            {"id":"agents","content":{"mod":"my-list"}},
            {"id":"agents","min":90,"size":{"weight":0.75},
             "content":{"mod":"sheet-side","props":{"part":"agents"}}}
        ]});
        assert!(foldable_agents(&mut tree));
        assert_eq!(tree["children"][0]["content"]["mod"], "my-list");
        let panel = &tree["children"][1];
        assert_eq!(panel["content"]["props"]["agents"], true);
        assert_eq!(panel["min"], 34);
        assert_eq!(panel["size"]["weight"], 0.75);
        assert!(!foldable_agents(&mut tree));
    }
    #[test]
    fn keep_personal_list_options() {
        let mut tree = json!({"options":{"example":true}});
        assert!(list_setting(&mut tree));
        assert_eq!(tree["options"]["example"], true);
        assert_eq!(
            tree["options"]["chat_list"]["choices"][0]["value"],
            "conversations"
        );
        assert!(!list_setting(&mut tree));
    }
    #[test]
    fn switch_features_preserves_the_active_tab_and_other_panels() {
        let tab = json!({"id":"main","content":{"tab":"active"},"size":{"weight":0.7}});
        let mut node = tab.clone();
        assert!(wrap(&mut node));
        for (matrix, agent) in [(true, false), (false, true), (true, true), (true, false)] {
            configure(&mut node, matrix, agent);
            assert!(!configure(&mut node, matrix, agent));
            let parts = &node["children"];
            assert_eq!(
                parts[0]["content"]["props"],
                json!({"matrix":matrix,"agent":agent,"replide":cfg!(feature = "replide")})
            );
            if agent {
                assert_eq!(parts[1]["children"][0], tab);
                assert_eq!(parts[2]["id"], "cerebro-compose");
            } else {
                assert_eq!(parts[1], tab);
                assert!(!node.to_string().contains("cerebro-agent"));
            }
        }
    }
    #[test]
    #[cfg(feature = "agent-chat")]
    fn preserve_workspace_and_panel() {
        let mut tree = json!({"children":[{"id":"sidebar"},{"id":"main","content":{"tab":"active"}},
            {"id":"panel","hidden":true}]});
        assert!(wrap(&mut tree));
        assert_eq!(tree["children"][0]["id"], "sidebar");
        assert_eq!(tree["children"][2]["hidden"], true);
        let stack = &tree["children"][1]["children"][1];
        assert_eq!(stack["active"], "main");
        assert_eq!(stack["children"][0]["content"]["tab"], "active");
        assert_eq!(stack["children"][1]["content"]["mod"], "cerebro-agent");
        assert!(stack["children"][2].is_null());
        assert_eq!(tree["children"][1]["children"][2]["id"], "cerebro-compose");
        assert!(!upgrade(&mut tree));
        let mut old = tree.clone();
        let parts = old["children"][1]["children"].as_array_mut();
        if let Some(parts) = parts {
            parts.pop();
            if let Some(blocks) = parts[1]["children"].as_array_mut() {
                blocks.push(
                    json!({"id":"matrix-surface","type":"block","content":{"mod":"cerebro-agent",
                    "props":{"surface":"matrix-surface"}}}),
                );
            }
        }
        assert!(upgrade(&mut old));
        assert_eq!(old, tree);
        assert!(!wrap(&mut json!({"id":"not-a-tab"})));
    }
}
