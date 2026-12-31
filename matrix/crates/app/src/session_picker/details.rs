// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Same controls for a live terminal and a saved agent session.
use super::*;

pub enum AgentAction {
    Show(PaneView),
    Share,
    ToggleDetails,
    ToggleScript,
}

pub enum Mirror {
    SignedOut,
    Checking,
    Unavailable,
    Linked(String),
}

pub struct ChatDetails {
    pub space: Option<AnyElement>,
    pub machine: Option<String>,
    pub session: Option<String>,
    pub mirror: Mirror,
}

fn identifier(id: &'static str, label: &'static str, copy: &'static str, value: String) -> Div {
    h_flex()
        .gap_2()
        .min_w_0()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
        .child(div().min_w_0().truncate().child(value.clone()))
        .child(crate::ui::copy_button(id, copy, value.into()))
}

type Handler = std::rc::Rc<dyn Fn(AgentAction, &mut Window, &mut App)>;

fn details_panel(info: ChatDetails, active: PaneView, action: Handler, cx: &App) -> Div {
    let mut panel = v_flex()
        .gap_1()
        .px_3()
        .py_2()
        .flex_none()
        .text_sm()
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Machine"))
                .child(info.machine.unwrap_or_else(|| "This computer".into())),
        );
    if let Some(space) = info.space {
        panel = panel.child(space);
    }
    if let Some(session) = info.session.filter(|id| !id.is_empty()) {
        panel = panel.child(identifier(
            "copy-session-id",
            "Session",
            "Copy session ID",
            session,
        ));
    }
    let mut row = h_flex().gap_2().child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child("Matrix mirroring"),
    );
    let status = match &info.mirror {
        Mirror::SignedOut => "Sign in to Matrix to check for a linked room.",
        Mirror::Checking => "Checking for a linked room…",
        Mirror::Unavailable => "No linked room available",
        Mirror::Linked(_) if active == PaneView::Matrix => "Viewing shared room",
        Mirror::Linked(_) => "Linked",
    };
    row = row.child(div().flex_1().min_w_0().child(status));
    if let Mirror::Linked(room) = info.mirror {
        if active != PaneView::Matrix {
            row = row.child(
                Button::new("open-linked-room")
                    .label("Open Matrix room")
                    .on_click(move |_, w, cx| action(AgentAction::Show(PaneView::Matrix), w, cx)),
            );
        }
        panel
            .child(row)
            .child(identifier("copy-room-id", "Room", "Copy room ID", room))
    } else {
        panel.child(row)
    }
}

pub(super) fn agent_bar(
    inset: Pixels,
    label: String,
    active: PaneView,
    terminal: bool,
    share: bool,
    script: Option<bool>,
    details: Option<ChatDetails>,
    action: impl Fn(AgentAction, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let action: Handler = std::rc::Rc::new(action);
    let mut buttons = h_flex().gap_1().flex_none();
    for (id, title, mode) in [
        ("agent-chat", "Chat", PaneView::Chat),
        ("agent-terminal", "Terminal", PaneView::Terminal),
    ] {
        if mode == PaneView::Terminal && !terminal {
            continue;
        }
        let selected = mode == active && script != Some(true);
        let button = switch_button(id, title, selected);
        let show = action.clone();
        buttons = buttons.child(if selected {
            button
        } else {
            button.on_click(move |_, w, cx| show(AgentAction::Show(mode), w, cx))
        });
    }
    if share {
        let show = action.clone();
        let selected = active == PaneView::Matrix && script != Some(true);
        let button = switch_button("agent-matrix", "Matrix", selected)
            .tooltip("Open or create an encrypted room for new messages. Approved devices can direct this agent.");
        buttons = buttons.child(if selected {
            button
        } else {
            button.on_click(move |_, w, cx| show(AgentAction::Share, w, cx))
        });
    }
    if let Some(selected) = script {
        let show = action.clone();
        buttons = buttons.child(
            switch_button("script-editor", "Script", selected)
                .tooltip("Edit code for the R console below")
                .on_click(move |_, w, cx| show(AgentAction::ToggleScript, w, cx)),
        );
    }
    let label = if active == PaneView::Matrix && label.is_empty() {
        "Matrix room".to_owned()
    } else {
        label
    };
    let toggle = action.clone();
    let bar = switch_bar(inset, cx)
        .child(buttons)
        .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
        .child(
            switch_button("agent-details", "Chat Details", details.is_some())
                .tooltip("Chat Details (Ctrl+Alt+I)")
                .on_click(move |_, w, cx| toggle(AgentAction::ToggleDetails, w, cx)),
        );
    v_flex()
        .flex_none()
        .child(bar)
        .when_some(details, |v, d| {
            v.child(details_panel(d, active, action, cx))
        })
        .into_any_element()
}
