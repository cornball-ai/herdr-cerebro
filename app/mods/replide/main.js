// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div } from "gpui-kit";
import { Editor, EditorState, h_flex, v_flex } from "gpui-base";
import { checking, focused, nextCommand, panes, props, run, shared, setShared, theme,
  writeTextFile } from "herdr";
import { helper, openScript } from "./console.js";
import { submission } from "./lines.js";
import { ScriptFiles, button } from "./files.js";

export default class Script extends View {
  init(_, cx) {
    // The palette opens a temporary copy. Only the split owns an editor.
    const overlay = props()?.overlay;
    if (overlay) {
      this.launching = true;
      if (!checking()) cx.timer.after(0, cx => openScript(cx, overlay));
      return;
    }
    this.pin = props()?.pin;
    this.files = new ScriptFiles(this, cx);
    this.load(this.files.doc);
    cx.bind_keys([["ctrl-enter","run-line"], ["ctrl-o","script-open"],
      ["ctrl-s","script-save"], ["ctrl-shift-s","script-as"]].map(([keystroke,action]) =>
      ({context:"CerebroScript > Input", keystroke, action})));
    if (checking()) return;
    // Hidden tabs don't render on blur. Observe the transition without
    // stealing focus back from a menu, overlay or another terminal.
    cx.timer.every(180, () => {
      const active = this.active();
      if (active && !this.wasActive) this.files.focus();
      this.wasActive = active;
    });
    cx.spawn(async () => {
      for (;;) {
        if (await nextCommand() === "focus" && this.active()) this.files.focus();
      }
    });
  }

  load(doc) {
    // A fresh editor isolates undo history when switching files.
    const ext = /\.([a-z0-9]+)$/i.exec(doc.path)?.[1].toLowerCase();
    const code = EditorState.new({language:ext || (this.pin?.program === "R" ? "r" : "text"),
      value:doc.text, line_numbers:true, tab_size:2, soft_wrap:false});
    code.on("change", (_, cx) => {
      if (this.code !== code) return;
      const dirty = code.value() !== this.files.doc.text;
      if (this.confirm || this.dirty !== dirty) {
        this.confirm = false;
        this.dirty = dirty;
        cx.notify();
      }
    });
    this.code?.release();
    this.code = code;
    this.dirty = false;
  }

  active() {
    const pin = this.pin;
    const f = focused();
    return pin && f?.tab === pin.tab && panes().some(p => p.pane === f.pane &&
      p.mod === "replide") && panes().some(p => p.tab === pin.tab &&
      p.pane === pin.pane && p.terminal === pin.address);
  }

  recordWork() {
    // The user can switch Spaces while a remote save is in flight. Only
    // the owning tab and completion time belong in shared state.
    const tab=this.pin?.tab;
    if (!tab) return;
    try {
      const key="replide.activity";
      const times={...shared(key), [tab]:Date.now()};
      setShared(key,Object.fromEntries(Object.entries(times).sort((a,b)=>b[1]-a[1]).slice(0,512)));
    } catch {
      // An unavailable sidebar must not turn a completed save or run into a failure.
    }
  }

  execute(cx) {
    if (this.busy) return;
    this.confirm = false;
    const source = this.code.value();
    const range = this.code.selected_range();
    const {text, next, append} = submission(source, range, this.pin?.program);
    const advance = () => {
      // Leave a selection intact. Don't move a cursor the user moved during the send.
      const now = this.code.selected_range();
      if (next === undefined || now.start !== range.start || now.end !== range.end ||
          this.code.value() !== source) return;
      this.code.set_selected_range({start:next, end:next});
      if (append && !this.files.doc.path) this.code.replace("\n");
    };
    this.error = "";
    if (!text.trim()) { advance(); cx.notify(); return; }
    this.busy = true;
    cx.notify();
    cx.spawn(async cx => {
      let sending = false;
      try {
        const ticket = await helper(["--ticket"]);
        if (!this.active()) throw Error("Focus this script and check its console.");
        await writeTextFile(ticket.dir + "/" + ticket.id + ".draft",
          JSON.stringify({pin:this.pin, text}), null);
        if (!this.active()) throw Error("Console changed. Nothing sent.");
        sending = true;
        const result = await helper(["--script", ticket.id], 95000);
        if (!result.sent) throw Error("Check the console before retrying.");
        this.recordWork();
        if (this.active()) advance();
      } catch (error) {
        this.error = sending && !error.refused
          ? "Delivery uncertain. Check the console before retrying."
          : String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  closeScript(cx) {
    const pane = panes().find(p => p.tab === this.pin?.tab && p.mod === "replide");
    if (!pane || this.busy) return;
    if (!this.confirm && this.dirty) {
      this.confirm = true;
      cx.notify();
      cx.timer.after(3500, cx => { this.confirm = false; cx.notify(); });
      return;
    }
    run("pane.close", {pane:pane.pane});
  }

  render(cx) {
    if (this.launching) return div().child("Opening script…");
    const t = theme();
    if (this.files.mode) return this.files.render(t);
    const title = this.pin ? this.pin.program + "  ·  " + this.pin.address : "No console";
    const {path, on} = this.files.doc;
    const host = on || "This computer";
    const hint = this.error || (this.busy ? "Working…" : path ?
      path.split("/").pop() + " · " + host : "Untitled");
    return v_flex().size_full().bg(t.background).text_color(t.foreground)
      .key_context("CerebroScript")
      .on_action("script-open", (_, cx) => { cx.stop_propagation(); this.files.start("open", cx); })
      .on_action("script-save", (_, cx) => { cx.stop_propagation(); this.files.start("save", cx); })
      .on_action("script-as", (_, cx) => { cx.stop_propagation(); this.files.start("as", cx); })
      .on_action("run-line", (_, cx) => { cx.stop_propagation(); this.execute(cx); })
      .child(h_flex().flex_none().h(34).px(10).gap(10).items_center().text_size(12)
        .child(div().font_medium().child(title))
        .child(div().flex_1().min_w(0).truncate().tooltip(this.error || (path ? host + " · " + path : hint))
          .text_color(this.error ? "#ec7373" : t.foreground).child((this.dirty ? "●  " : "") + hint))
        .child(button(t, "open", "Open", cx => this.files.start("open", cx)).tooltip("Open · Ctrl+O"))
        .child(button(t, "save", "Save", cx => this.files.start("save", cx)).tooltip("Save · Ctrl+S"))
        .child(button(t, "as", "Save As", cx => this.files.start("as", cx)).tooltip("Save As · Ctrl+Shift+S"))
        .child(div().id("run").rounded(6).bg(t.border).px(10).py(4).cursor_pointer()
          .tooltip("Run line or selection · Ctrl+Enter")
          .on_click((_, cx) => { this.code.focus(); this.execute(cx); }).child("▶  Run"))
        .child(div().id("close-script").px(6).py(4).rounded(6).cursor_pointer()
          .tooltip("Close this scratch script and keep the console")
          .hover(s => s.bg(t.border)).on_click((_, cx) => this.closeScript(cx))
          .child(this.confirm ? "Discard script?" : "×")))
      .child(Editor.new(this.code).flex_1().min_h(0));
  }
}
