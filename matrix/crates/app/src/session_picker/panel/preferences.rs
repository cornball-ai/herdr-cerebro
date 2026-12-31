// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local list preferences. Filtering never mutates membership or closes a terminal.
use super::*;

const DEFAULT_DAYS: u16 = 30;
const DAY_MS: i64 = 86_400_000;
const AGES: [(u16, &str); 5] = [
    (7, "7 days"),
    (30, "30 days"),
    (90, "90 days"),
    (180, "180 days"),
    (0, "Never"),
];

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) enum Machine {
    #[default]
    All,
    Local,
    Remote(String),
    Matrix,
}

impl Machine {
    fn label(&self) -> &str {
        match self {
            Self::All => "All machines",
            Self::Local => "This computer",
            Self::Remote(name) => name,
            Self::Matrix => "Matrix only",
        }
    }

    fn for_host(host: Option<&str>) -> Self {
        match host {
            Some(name) if !name.is_empty() => Self::Remote(name.into()),
            _ => Self::Local,
        }
    }

    fn for_row(row: &Conversation, spaces: &[ChatSpace]) -> Self {
        if let Some(key) = &row.space {
            if let Some(space) = spaces.iter().find(|s| s.keys.contains(key)) {
                return Self::for_host(space.machine.as_deref());
            }
            return Self::for_host(row.activity.as_ref().and_then(|a| a.machine.as_deref()));
        }
        if let Some(s) = &row.session {
            return Self::for_host(s.machine.as_deref());
        }
        Self::Matrix
    }
}

fn older(row: &Conversation, now: i64, days: u16) -> bool {
    days != 0
        && row.time > 0
        && !row.pinned
        && !row.active_turn()
        && row.time < now.saturating_sub(i64::from(days) * DAY_MS)
}

impl Panel {
    fn days(&self) -> u16 {
        self.local
            .get("sidebar")
            .and_then(|prefs| prefs.inactive_days)
            .unwrap_or(DEFAULT_DAYS)
    }

    pub(super) fn reset_scope(&mut self) {
        self.machine = Machine::All;
        self.include_older = false;
    }

    pub(super) fn includes(
        &self,
        row: &Conversation,
        spaces: &[ChatSpace],
        searching: bool,
        now: i64,
    ) -> bool {
        if self.filter == Filter::Hidden {
            return true;
        }
        if self.machine != Machine::All && self.machine != Machine::for_row(row, spaces) {
            return false;
        }
        searching
            || self.include_older
            || self.filter == Filter::Unread
            || !older(row, now, self.days())
    }
}

impl ConversationSidebar {
    pub(super) fn scope_bar(&self, cx: &mut Context<Self>) -> Div {
        let mut machines = self.picker.read(cx).machines.clone();
        machines.extend(self.spaces.iter().filter_map(|s| s.machine.clone()));
        machines.sort();
        machines.dedup();
        let weak = cx.weak_entity();
        let picker = Button::new("filter-machines")
            .ghost()
            .label(self.panel.machine.label().to_owned())
            .icon(IconName::ChevronDown)
            .tooltip("Filter conversations by machine")
            .dropdown_menu(move |mut menu, _, _| {
                for scope in [Machine::All, Machine::Local]
                    .into_iter()
                    .chain(machines.iter().cloned().map(Machine::Remote))
                    .chain([Machine::Matrix])
                {
                    let side = weak.clone();
                    menu = menu.item(PopupMenuItem::new(scope.label().to_owned()).on_click(
                        move |_, _, cx| {
                            let _ = side.update(cx, |s, cx| {
                                s.panel.machine = scope.clone();
                                s.revealed = None;
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        h_flex()
            .px_1()
            .w_full()
            .justify_between()
            .items_center()
            .child(picker)
            .when(
                self.panel.days() > 0 && self.panel.filter != Filter::Unread,
                |row| {
                    let label = if self.panel.include_older {
                        "Hide older"
                    } else {
                        "Show older"
                    };
                    row.child(Button::new("include-older").ghost().label(label).on_click(
                        cx.listener(|side, _, _, cx| {
                            side.panel.include_older = !side.panel.include_older;
                            side.revealed = None;
                            cx.notify();
                        }),
                    ))
                },
            )
    }

    pub fn list_settings(sidebar: &Entity<Self>, cx: &mut App) -> AnyView {
        cx.new(|_| ListSettings(sidebar.clone())).into()
    }

    pub(super) fn set_grouping(&mut self, grouped: bool, cx: &mut Context<Self>) {
        self.panel
            .local
            .entry("sidebar".into())
            .or_default()
            .by_space = grouped;
        self.panel.filter = Filter::All;
        self.panel.pending = None;
        self.panel.selection = None;
        self.revealed = None;
        self.save(cx);
    }
}

struct ListSettings(Entity<ConversationSidebar>);

impl Render for ListSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let side = self.0.read(cx);
        let days = side.panel.days();
        let grouped = side.panel.grouped();
        let mut layout = h_flex().gap_2().flex_wrap();
        for (value, label) in [(false, "Conversations"), (true, "Spaces")] {
            layout = layout.child(switch_button(label, label, grouped == value).on_click(
                cx.listener(move |page, _, _, cx| {
                    page.0.update(cx, |s, cx| s.set_grouping(value, cx));
                    cx.notify();
                }),
            ));
        }
        let mut limits = h_flex().gap_2().flex_wrap();
        for (value, label) in AGES {
            limits = limits.child(switch_button(label, label, value == days).on_click(
                cx.listener(move |page, _, _, cx| {
                    page.0.update(cx, |s, cx| {
                        s.panel
                            .local
                            .entry("sidebar".into())
                            .or_default()
                            .inactive_days = Some(value);
                        s.panel.include_older = false;
                        s.revealed = None;
                        s.save(cx);
                    });
                    cx.notify();
                }),
            ));
        }
        v_flex().id("list-settings").size_full().overflow_y_scroll().p_4().gap_3()
            .bg(cx.theme().background).text_color(cx.theme().foreground)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Show rows for"))
            .child(layout)
            .child(div().mt_3().font_weight(FontWeight::SEMIBOLD).child("Hide inactive conversations after"))
            .child(limits)
            .child(div().text_sm().child("Pinned and active conversations stay visible. New activity brings a conversation back."))
            .child(div().text_sm().child("Search includes older conversations. To see them all, open the sidebar filters and choose Show older."))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentActivity, ChatSpace, Conversation, DAY_MS, DEFAULT_DAYS, Facts, Machine, older,
    };

    fn chat(time: i64) -> Conversation {
        Conversation {
            space: None,
            activity: None,
            facts: Facts::default(),
            title: "Chat".into(),
            time,
            pinned: false,
            owner: "@me:test".into(),
            room: Some("!a:test".into()),
            session: None,
        }
    }

    #[test]
    fn inactivity_limit_preserves_unknown_dates_pins_and_work_in_progress() {
        let now = DAY_MS * 100;
        let mut row = chat(now - DAY_MS * DEFAULT_DAYS as i64);
        assert!(!older(&row, now, DEFAULT_DAYS));
        row.time -= 1;
        assert!(older(&row, now, DEFAULT_DAYS));
        assert!(!older(&row, now, 0));
        assert!(!older(&row, now, 90));
        row.pinned = true;
        assert!(!older(&row, now, DEFAULT_DAYS));
        row.pinned = false;
        row.activity = Some(AgentActivity {
            program: "Codex".into(),
            machine: None,
            status: "working",
            changed_ms: 0,
        });
        assert!(!older(&row, now, DEFAULT_DAYS));
        assert!(!older(&chat(0), now, DEFAULT_DAYS));
        assert!(!older(&chat(now), now, DEFAULT_DAYS));
    }

    #[test]
    fn a_mirrored_terminal_uses_its_machine_even_if_the_room_is_typing() {
        let mut row = chat(1);
        assert_eq!(Machine::for_row(&row, &[]), Machine::Matrix);
        row.space = Some("terminal/p1".into());
        let space = ChatSpace {
            id: "a".into(),
            name: "A".into(),
            active: false,
            machine: Some("remote".into()),
            keys: vec!["terminal/p1".into()],
        };
        assert_eq!(
            Machine::for_row(&row, &[space]),
            Machine::Remote("remote".into())
        );
        assert_eq!(Machine::for_row(&row, &[]), Machine::Local);
    }
}
