// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// agents.js is Herdr 0.1.21's sheet-side AgentList with Cerebro titles (Apache-2.0).
import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { agents, checking, layout, openOverlay, run, shared, setShared } from "herdr";
import { AgentList, groupedBySpace } from "./agents.js";
import { iconButton, isNarrow } from "./recent.js";

const HEIGHT = 34;
const PREVIOUS = "cerebro.agents-size";

function agentSize(node) {
  if (node?.id === "agents") return node.size;
  for (const child of node?.children || []) {
    const size = agentSize(child);
    if (size) return size;
  }
}

function toggle(size, closed) {
  if (!closed) {
    setShared(PREVIOUS, size || {weight:1});
    run("layout.resize", {id:"agents", px:HEIGHT});
    return;
  }
  const saved = shared(PREVIOUS);
  const larger = saved?.px > HEIGHT ? {px:saved.px} : {weight:saved?.weight || 1};
  run("layout.resize", {id:"agents", ...larger});
}

export class AgentsPanel {
  constructor(cx) { this.list = new AgentList(cx, !checking()); }
  render(t) {
    const narrow = isNarrow();
    const size = agentSize(layout());
    const closed = size?.px <= HEIGHT;
    const all = agents();
    const waiting = all.filter(a => a.status === "blocked").length;
    const grouped = groupedBySpace();
    // Keep Herdr's pending pins and agent shortcuts in sync even when folded.
    const rows = this.list.rows(t, narrow);
    const action = closed ? "Expand Agents" : "Collapse Agents";
    const title = h_flex().flex_none().h(HEIGHT).px(narrow ? 0 : 12).gap(2).items_center()
      .text_size(11.5).font_medium().text_color(t.dim)
      .when(narrow, el => el.justify_center())
      .when(!narrow, el => el
        .child(h_flex().id("agents-title").flex_1().min_w(0).pl(4).h(26).items_center().gap(6)
          .cursor_pointer().tooltip(action).on_click(() => toggle(size, closed))
          .child("Agents").child(String(all.length))
          .when(waiting > 0 && (closed || grouped), e => e.child(div().truncate().text_color(t.blocked)
            .child(waiting + (waiting === 1 ? " needs you" : " need you")))))
        .child(iconButton(t, "sort-agents", grouped ? "layers" : "clock", "Sort agents",
          () => openOverlay({mod:"agents", kind:"popup", width:200, height:140,
            props:{sortMenu:true}}))))
      .child(iconButton(t, "fold-agents", closed ? "chevron-right" : "chevron-down",
        action, () => toggle(size, closed), 13));
    const panel = v_flex().size_full().min_h(0).text_size(13).child(title);
    if (closed) return panel;
    return panel.when(!narrow && !all.length, el => el.child(div().px(16)
      .text_size(12).text_color(t.dim).child("Agents appear here when they report status.")))
      .child(v_flex().id("sheet-agents").flex_1().min_h(0).px(narrow ? 0 : 8)
        .overflow_y_scrollbar().mode("hover").children(rows));
  }
}
