use super::*;
use twayblade_core::agent_cards::Block;

impl MatrixApp {
    pub(super) fn agent_card_list(
        &self,
        message: &crate::backend::Message,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut list = v_flex().gap(px(4.)).min_w_0();
        let mut next_visible = 0;
        for (index, block) in message.agent_blocks.iter().enumerate() {
            if index < next_visible {
                continue;
            }
            if block.is_tool() && (index == 0 || !message.agent_blocks[index - 1].is_tool()) {
                let count = message.agent_blocks[index..]
                    .iter()
                    .take_while(|b| b.is_tool())
                    .count();
                if count > 1 {
                    let key = format!(
                        "tools-{}-{}-{}-{index}",
                        self.snapshot.account_instance, self.snapshot.selected_room, message.id
                    );
                    let expanded = self.expanded_agent_cards.contains(&key);
                    let label = format!("{} {count} tool calls", if expanded { "▾" } else { "▸" });
                    list = list.child(
                        Button::new(SharedString::from(key.clone()))
                            .ghost()
                            .label(label.clone())
                            .accessibility_label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.expanded_agent_cards.remove(&key) {
                                    this.expanded_agent_cards.insert(key.clone());
                                }
                                cx.notify();
                            })),
                    );
                    if !expanded {
                        next_visible = index + count;
                        continue;
                    }
                }
            }
            let make_text = |text: &str| {
                div()
                    .text_size(px(f32::from(self.preferences.appearance.message_size) * self.workspace_scale))
                    .child(text.to_owned())
            };
            match block {
                Block::Text(text) => {
                    list = list.child(
                        self.conversation_markdown(
                            SharedString::from(format!("agent-text-{}-{index}", message.id)),
                            twayblade_core::rich_text::incoming_markdown(text)
                                .as_ref()
                                .map(model::rich_markdown)
                                .unwrap_or_else(|| model::plain_text(text)),
                            false,
                            cx,
                        ),
                    )
                }
                Block::Card {
                    title,
                    status,
                    details,
                    ..
                } => {
                    let key = format!(
                        "agent-{}-{}-{}-{index}",
                        self.snapshot.account_instance, self.snapshot.selected_room, message.id
                    );
                    let expanded = self.expanded_agent_cards.contains(&key);
                    let label = if status.is_empty() {
                        title.clone()
                    } else {
                        format!("{title} · {status}")
                    };
                    let mut card = v_flex()
                        .min_w_0()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(px(6.))
                        .p(px(5.));
                    if details.is_empty() {
                        card = card.child(make_text(&label));
                    } else {
                        let label = if expanded {
                            format!("▾ {label}")
                        } else {
                            format!("▸ {label}")
                        };
                        card = card.child(
                            Button::new(SharedString::from(key.clone()))
                                .ghost()
                                .accessibility_label(label.clone())
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.expanded_agent_cards.remove(&key) {
                                        this.expanded_agent_cards.insert(key.clone());
                                    }
                                    cx.notify();
                                })),
                        );
                        if expanded {
                            for (part, detail) in details.iter().enumerate() {
                                card = card.child(
                                    TextView::markdown(
                                        SharedString::from(format!(
                                            "agent-detail-{}-{index}-{part}",
                                            message.id
                                        )),
                                        model::plain_text(detail),
                                    )
                                    .selectable(true),
                                );
                            }
                        }
                    }
                    list = list.child(card);
                }
            }
        }
        list.into_any_element()
    }
}
