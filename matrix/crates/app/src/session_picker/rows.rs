// One row model for Matrix, native chats and terminal-only Spaces.
use super::*;
use gpui_kit::component::Sizable;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentActivity {
    pub program: String,
    pub machine: Option<String>,
    pub status: &'static str,
    pub changed_ms: i64,
}

fn program_label(provider: &str) -> &str {
    match provider {
        "codex" | "codex-cli" => "Codex",
        "claude" | "claude-code" => "Claude Code",
        "corteza" => "Corteza",
        other => other,
    }
}

impl Conversation {
    pub(super) fn active_turn(&self) -> bool {
        self.activity.as_ref().is_some_and(|a| matches!(a.status, "working" | "typing"))
    }

    pub(super) fn section(&self) -> u8 {
        if self.pinned { 0 } else if self.active_turn() { 1 } else { 2 }
    }

    pub(super) fn order(&self) -> (u8, std::cmp::Reverse<i64>) {
        (self.section(), std::cmp::Reverse(self.time))
    }

    fn activity_label(&self, now: i64) -> String {
        if self.active_turn() {
            elapsed(now, self.time)
        } else {
            chat_time(now, self.time)
        }
    }

    fn program(&self) -> Option<&str> {
        self.activity
            .as_ref()
            .map(|a| a.program.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| self.session.as_ref().map(|s| s.provider.as_str()))
            .map(program_label)
    }

    fn subtitle(&self, detail: String) -> String {
        let Some(a) = &self.activity else {
            return detail;
        };
        let state = match a.status {
            "done" => "Finished",
            "working" => "Working…",
            "typing" => "Typing…",
            "blocked" => "Needs your reply",
            "idle" => "Idle",
            _ => return detail,
        };
        self.program()
            .map_or_else(|| state.to_owned(), |p| format!("{p}: {state}"))
    }

    pub(super) fn tile(
        &self,
        title: String,
        detail: String,
        image: Option<AnyElement>,
        unread: u64,
        now: i64,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let status = self.activity.as_ref().map(|a| a.status);
        let needs_reply = status == Some("blocked");
        let count = unread.max(u64::from(status == Some("done")));
        let badge = needs_reply || count > 0;
        let machine = self
            .activity
            .as_ref()
            .and_then(|a| a.machine.as_deref())
            .or_else(|| self.session.as_ref().and_then(|s| s.machine.as_deref()));
        let icon = match self.program().filter(|_| self.facts.bot) {
            Some("Codex") => Some("icons/codex.svg"),
            Some("Claude Code") => Some("icons/claude.svg"),
            _ => None,
        };
        let avatar = image.unwrap_or_else(|| initials(&title, cx).into_any_element());
        let avatar = div()
            .relative()
            .flex_none()
            .child(avatar)
            .when_some(icon, |tile, icon| {
                tile.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .rounded_full()
                        .bg(theme.background)
                        .child(img(icon).size(rems(0.94)).rounded_full()),
                )
            });
        let subtitle = self.subtitle(detail);
        let faded = theme.muted_foreground;
        let accent = crate::theme::control_ink(theme.sidebar, theme.primary);
        let mut bottom = h_flex()
            .gap_1()
            .when(status == Some("working"), |v| {
                v.child(
                    gpui_kit::component::spinner::Spinner::new()
                        .small()
                        .color(accent),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(rems(0.85))
                    .text_color(if badge { theme.foreground } else { faded })
                    .child(subtitle),
            );
        for (enabled, label) in [(self.facts.muted, "Muted"), (self.facts.low, "Low")] {
            if enabled {
                bottom = bottom.child(div().text_xs().text_color(faded).child(label));
            }
        }
        if badge {
            bottom = bottom.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(rems(1.24))
                    .h(rems(1.24))
                    .px_1()
                    .rounded_full()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(theme.primary)
                    .text_color(theme.primary_foreground)
                    .child(if needs_reply {
                        "@".into()
                    } else {
                        count.to_string()
                    }),
            );
        }
        h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(avatar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(rems(0.98))
                                    .font_weight(if badge {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .child(title),
                            )
                            .when_some(machine, |v, m| {
                                v.child(
                                    div()
                                        .max_w(relative(0.32))
                                        .truncate()
                                        .text_xs()
                                        .text_color(faded)
                                        .child(m.to_owned()),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(if badge { accent } else { faded })
                                    .child(self.activity_label(now)),
                            ),
                    )
                    .child(bottom),
            )
    }
}

fn initials(title: &str, cx: &App) -> Div {
    let mut tint = crate::theme::avatar_color(title);
    tint.s = 0.7;
    let dark = cx.theme().is_dark();
    let fill = Hsla {
        l: if dark { 0.22 } else { 0.93 },
        ..tint
    };
    let ink = Hsla {
        l: if dark { 0.83 } else { 0.37 },
        ..tint
    };
    div()
        .size(rems(2.35))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(fill)
        .text_color(crate::theme::control_ink(fill, ink))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(rems(0.91))
        .child(crate::theme::initials(title))
}

fn chat_time(now: i64, at: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    let Some(time) = crate::model::local_time(at) else {
        return String::new();
    };
    let Some(today) = crate::model::day_of(now) else {
        return String::new();
    };
    time.strftime(if time.date() == today {
        "%-I:%M %p"
    } else {
        "%b %-d"
    })
    .to_string()
}

fn elapsed(now: i64, at: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    let minutes = now.saturating_sub(at).max(0) / 60_000;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        1440..10080 => format!("{}d", minutes / 1440),
        _ => crate::model::local_time(at)
            .map(|time| time.strftime("%b %-d").to_string())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentActivity, Conversation, Facts, elapsed};

    #[test]
    fn status_needs_a_live_report() {
        let mut row = Conversation {
            space: Some("one".into()),
            activity: None,
            facts: Facts::default(),
            title: "Local".into(),
            time: 11,
            pinned: false,
            owner: String::new(),
            room: None,
            session: None,
        };
        assert_eq!(row.subtitle("Last message".into()), "Last message");
        row.activity = Some(AgentActivity {
            program: "codex".into(),
            machine: None,
            status: "working",
            changed_ms: 10,
        });
        assert_eq!(row.subtitle(String::new()), "Codex: Working…");
    }

    #[test]
    fn active_rooms_follow_pins_then_return_to_message_order() {
        fn row(title: &str, time: i64, pinned: bool, status: Option<&'static str>) -> Conversation {
            Conversation {
                space: None,
                activity: status.map(|status| AgentActivity {
                    program: String::new(),
                    machine: None,
                    status,
                    changed_ms: 0,
                }),
                facts: Facts::default(),
                title: title.to_owned(),
                time,
                pinned,
                owner: String::new(),
                room: Some(title.to_owned()),
                session: None,
            }
        }
        let mut rows = [
            row("new", 9, false, None),
            row("agent", 2, false, Some("working")),
            row("pinned", 1, true, Some("working")),
            row("human", 3, false, Some("typing")),
            row("done", 8, false, Some("done")),
        ];
        rows.sort_by_key(Conversation::order);
        assert_eq!(rows.each_ref().map(|r| r.title.as_str()),
            ["pinned", "human", "agent", "new", "done"]);
        assert_eq!(rows[1].subtitle("Last".into()), "Typing…");
        let noon = jiff::civil::date(2026, 6, 15)
            .at(12, 5, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .unwrap();
        let now = noon.timestamp().as_millisecond();
        let clock = "12:05 PM";
        for status in ["idle", "done", "blocked"] {
            let mut bot = row("bot", now, false, Some(status));
            bot.facts.bot = true;
            assert_eq!(bot.activity_label(now), clock);
        }
        for status in ["working", "typing"] {
            assert_eq!(row("active", now - 120_000, false, Some(status)).activity_label(now), "2m");
        }
        rows[1].activity = None;
        rows[2].activity = None;
        rows.sort_by_key(Conversation::order);
        assert_eq!(rows.each_ref().map(|r| r.title.as_str()),
            ["pinned", "new", "done", "human", "agent"]);
    }

    #[test]
    fn activity_time_is_relative_and_handles_clock_skew() {
        assert_eq!(elapsed(100, 0), "");
        assert_eq!(elapsed(100, 110), "now");
        assert_eq!(elapsed(120_001, 1), "2m");
        assert_eq!(elapsed(3_600_001, 1), "1h");
        assert_eq!(elapsed(86_400_001, 1), "1d");
    }
}
