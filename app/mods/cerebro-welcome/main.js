// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { appHome, checking, props, run, theme, writeTextFile } from "herdr";

export default class Welcome extends View {
  init(_, cx) {
    this.focus = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    if (!checking()) cx.timer.after(90, () => this.focus.focus());
    this.options = [null, ...(checking() ? ["default", "work"] : props().cores)];
    this.index = 0;
  }

  async accept(cx) {
    if (this.busy || checking()) return;
    this.busy = true;
    cx.notify();
    try {
      await writeTextFile(appHome() + "/choice", JSON.stringify(this.options[this.index]), null);
      run("app.quit");
    } catch {
      this.busy = false;
      this.error = "Could not save this choice. Close the window and try again.";
      cx.notify();
    }
  }

  render() {
    const t = theme();
    const list = v_flex().gap(8).id("cores").min_h(0).overflow_y_scrollbar().track_scroll(this.scroll);
    this.options.forEach((name, i) => {
      const selected = this.index === i;
      const label = name === null ? "Create a separate Core" : "Use existing Core · " + name;
      list.child(h_flex().id("core-" + i).p(14).rounded(10).gap(12).items_center()
        .bg(selected ? t.selected : t.raised).border_1().flex_none()
        .border_color(selected ? t.accent : t.border).cursor_pointer()
        .accessibility_label(label).hover(s => s.bg(t.hover))
        .on_click((_, cx) => { this.index = i; this.focus.focus(); cx.notify(); })
        .child(div().size(16).rounded(8).border_1().border_color(t.muted)
          .when(selected, el => el.bg(t.accent)))
        .child(v_flex().min_w(0).flex_1().gap(4)
          .child(div().font_semibold().truncate().tooltip(label).child(label))
          .child(div().text_size(13).text_color(t.muted).child(name === null
            ? "Start with an empty workspace. Keep existing sessions separate."
            : "Use this Core’s machines, Spaces and running terminals."))));
    });
    return v_flex().size_full().justify_center().items_center().p(24)
      .bg(t.background).text_color(t.foreground).text_size(15)
      .track_focus(this.focus).on_key_down((e, cx) => {
        if (e.key === "escape") run("app.quit");
        else if (e.key === "enter") this.accept(cx);
        else if (e.key === "up" || e.key === "down") {
          const length = this.options.length;
          this.index = (this.index + (e.key === "down" ? 1 : -1) + length) % length;
          this.scroll.scroll_to_item(this.index);
          cx.notify();
        } else return;
        cx.stop_propagation();
      })
      .child(v_flex().w_full().max_w(560).min_h(0).gap(16)
        .child(div().font_semibold().text_size(24).child("Choose a Herdr Core"))
        .child(div().text_color(t.muted).child(
          "Cerebro keeps its own settings and shortcuts. Your Herdr profile stays intact."))
        .child(list)
        .child(div().text_size(14).child(
          "Choose only a Core you trust. Programs under your desktop login can access your Matrix account, even in a separate Core."))
        .when(!!this.error, el => el.child(this.error))
        .child(h_flex().gap(10).justify_end()
          .child(div().id("cancel").rounded(8).px(16).py(10).cursor_pointer()
            .hover(s => s.bg(t.hover)).on_click(() => run("app.quit")).child("Cancel"))
          .child(div().id("continue").rounded(8).px(18).py(10).font_semibold()
            .bg(t.selected).border_1().border_color(t.accent).cursor_pointer()
            .hover(s => s.bg(t.hover)).on_click((_, cx) => this.accept(cx))
            .child(this.busy ? "Opening…" : this.index ? "Use this Core" : "Start separately"))));
  }
}
