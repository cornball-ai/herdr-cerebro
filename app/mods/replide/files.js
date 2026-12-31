// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState } from "gpui-base";
import { exec, machines, panes, readTextFile, writeTextFile } from "herdr";
import { helper } from "./console.js";
import { absolute, decision, documentFor, encoded, machine } from "./document.js";

// Start at the console directory. Switching machines starts in that machine’s home.
// Paths are positional arguments. A directory listing never reads file bodies.
const list = `
set -eu
unset CDPATH
cd "\${1:-$HOME}"
printf '%s\\0%s\\0' "$HOME" "$PWD"
n=0
for f in ./* ./.[!.]* ./..?*; do
  [ -e "$f" ] || continue
  if [ -d "$f" ]; then kind=d; elif [ -f "$f" ]; then kind=f; else continue; fi
  printf '%s\\0%s\\0' "$kind" "\${f#./}"
  n=$((n+1))
  if [ "$n" = 2000 ]; then break; fi
done`;

export function button(t, id, label, fn, primary = false) {
  return div().id(id).px(9).py(4).rounded(6).flex_none().cursor_pointer()
    .bg(primary ? t.solid : t.raised).text_color(primary ? t.solid_foreground : t.foreground)
    .hover(s => s.opacity(0.8)).on_click((_, cx) => fn(cx)).child(label);
}

async function ticket(text) {
  const {dir, id} = await helper(["--ticket"]);
  await writeTextFile(dir + "/" + id + ".draft", text, null);
  return id;
}

async function write(on, path, text, expected) {
  if (on === null) return writeTextFile(path, text, expected);
  const before = expected === null ? "new" : await ticket(expected);
  const result = await helper(["--save-script", on, path, await ticket(text), before], 42000);
  if (!result.saved) throw Error("Save unconfirmed. Check the file before retrying.");
}

export class ScriptFiles {
  constructor(editor, cx) {
    this.editor = editor;
    this.doc = documentFor();
    this.input = InputState.new({placeholder:"File name or path"});
    this.input.on("submit", (_, cx) => this.choose(cx));
    this.input.on("change", (_, cx) => {
      this.choosing = false;
      this.page = 0;
      this.confirm = null;
      cx.notify();
    });
    cx.bind_keys([{context:"ScriptFiles > Input", keystroke:"escape", action:"cancel-files"}]);
  }

  focus() {
    if (this.mode) this.input.focus();
    else this.editor.code.focus();
  }

  finish(cx) {
    this.mode = "";
    this.confirm = null;
    this.entries = [];
    this.editor.error = "";
    cx.notify();
    cx.timer.after(20, () => { if (this.editor.active()) this.focus(); });
  }

  job(cx, action) {
    const e = this.editor;
    if (e.busy) return;
    e.error = "";
    e.busy = true;
    cx.notify();
    cx.spawn(async cx => {
      try { await action(cx); }
      catch (err) {
        const msg = String(err.message || err).replace(/^`herdr\.\w+`: /, "");
        e.error = /file changed/i.test(msg) ?
          "File changed on disk. Reopen it or use Save As to keep your edits." : msg;
      }
      finally { e.busy = false; cx.notify(); }
    });
  }

  start(mode, cx) {
    const e = this.editor;
    if (e.busy || this.mode) return;
    e.confirm = false;
    if (mode === "save" && this.doc.path) {
      this.job(cx, cx => this.save(this.doc.path, this.doc.raw, this.doc.on, cx));
      return;
    }
    this.mode = mode === "open" ? "open" : "save";
    this.on = this.doc.path ? this.doc.on : machine(e.pin.address);
    const console = panes().find(p => p.pane === e.pin.pane && p.terminal === e.pin.address);
    const cwd = console?.cwd;
    const i = this.doc.path.lastIndexOf("/");
    this.browse(i >= 0 ? this.doc.path.slice(0,i) || "/" : cwd?.startsWith("/") ? cwd : "",
      cx, this.mode === "save" ? this.doc.path.slice(i + 1) : "");
  }

  selectMachine(on, cx) {
    if (this.editor.busy) return;
    const name = this.mode === "save" ? this.input.value().split("/").pop() : "";
    this.on = on;
    this.browse("", cx, name);
  }

  browse(folder, cx, name = "") {
    if (this.editor.busy) return;
    this.choosing = false;
    this.home = null;
    this.confirm = null;
    this.entries = [];
    this.folder = folder;
    this.page = 0;
    this.input.set_value(name);
    this.job(cx, async cx => {
      const result = await exec("sh", ["-c", list, "script", folder], {on:this.on, timeout:8000});
      if (result.code) throw Error("Could not list this folder. Check the machine and path.");
      const [home, current, ...items] = result.stdout.split("\0");
      if (!current?.startsWith("/")) throw Error("The folder is unavailable.");
      this.home = home;
      this.folder = current;
      for (let i = 0; i+1 < items.length; i += 2) {
        if (!/[\x00-\x1f\x7f\uFFFD]/.test(items[i+1])) {
          this.entries.push({name:items[i+1], dir:items[i] === "d"});
        }
      }
      this.entries.sort((a,b) => Number(b.dir) - Number(a.dir));
      if (this.editor.active()) {
        this.input.focus();
        if (this.input.value() === name) this.input.set_selected_range({start:0, end:name.length});
      }
    });
  }

  choose(cx) {
    if (!this.mode || this.editor.busy || this.confirm || this.choosing) return;
    const name = this.input.value();
    let path;
    try { path = absolute(name, this.folder, this.home); }
    catch (err) { this.editor.error = err.message; cx.notify(); return; }
    if (name === "~" || name === ".." || name.endsWith("/") ||
        this.entries.some(entry => entry.name === name && entry.dir)) {
      this.browse(path, cx);
      return;
    }
    this.job(cx, async cx => {
      const disk = await readTextFile(path, {on:this.on});
      if (name !== this.input.value()) return;
      // Herdr decodes remote reads lossily. Don't edit a possibly damaged copy.
      if (this.on && disk?.includes("\uFFFD")) {
        throw Error("The remote file contains replacement characters. Check its UTF-8 encoding.");
      }
      const on = this.on;
      const op = decision(this.mode, path, this.doc, this.editor.dirty, disk, on);
      if (disk !== null) documentFor(path, disk, on);
      const request = {op, path, disk, on};
      if (op === "discard" || op === "replace") this.confirm = request;
      else await this.apply(request, cx);
    });
  }

  async apply({op, path, disk, on}, cx) {
    this.confirm = null;
    if (op === "save" || op === "replace") return this.save(path, disk, on, cx);
    const doc = documentFor(path, disk, on);
    this.editor.load(doc);
    this.doc = doc;
    this.finish(cx);
  }

  async save(path, expected, on, cx) {
    const e = this.editor;
    const doc = documentFor(path, encoded(this.doc, e.code.value()), on);
    await write(on, path, doc.raw, expected);
    e.recordWork();
    this.doc = doc;
    e.dirty = e.code.value() !== doc.text;
    this.finish(cx);
  }

  render(t) {
    const e = this.editor, confirm = this.confirm;
    const title = this.mode === "open" ? "Open" : "Save As";
    const cancel = cx => { if (!e.busy) this.finish(cx); };
    const header = h_flex().gap(6).items_center().flex_none()
      .child(div().font_medium().child(title))
      .child(button(t, "machine", (this.on || "This computer") + " ▾", cx => {
        if (e.busy) return;
        this.choosing = !this.choosing;
        this.input.focus();
        this.confirm = null;
        cx.notify();
      }).tooltip("Choose a file location. The console stays where it is."))
      .child(div().flex_1().min_w(0).truncate().tooltip(this.folder).child(this.folder || "~"))
      .child(button(t, "home", "Home", cx => this.browse("", cx)))
      .child(button(t, "up", "Up", cx => this.browse(this.folder + "/..", cx)))
      .child(button(t, "cancel", "Cancel", cancel));
    const view = v_flex().size_full().p(10).gap(7).bg(t.background).text_color(t.foreground)
      .text_size(13).key_context("ScriptFiles")
      .on_action("cancel-files", (_, cx) => { cx.stop_propagation(); cancel(cx); })
      .child(header)
      .child(h_flex().gap(6).items_center().flex_none()
        .child(Input.new(this.input).flex_1().min_w(0).h(32).px(8).border_1().border_color(t.input)
          .rounded(6).text_color(t.foreground).bg(t.background))
        .when(!this.choosing, el => el.child(button(t, "accept",
          this.mode === "open" ? "Open" : "Save", cx => this.choose(cx), true))));
    if (this.choosing) {
      const hosts = v_flex().id("machines").flex_1().min_h(0).overflow_y_scrollbar();
      for (const {name, layout} of machines()) {
        const label = name || "This computer";
        const ready = name === null || layout === "ready";
        hosts.child(h_flex().h(30).items_center().gap(8).flex_none()
          .child(ready ? button(t, "host-" + label, label, cx => this.selectMachine(name, cx)) :
            div().text_color(t.dim).child(label + " · " + layout))
          .when(name === this.on, el => el.child("✓")));
      }
      return view.child(hosts);
    }
    if (confirm) {
      const discard = confirm.op === "discard";
      return view.child(h_flex().items_center().gap(8)
        .child(div().flex_1().min_w(0).truncate().tooltip(confirm.path).child(discard ?
          "Discard unsaved edits and open " + confirm.path + "?" : "Replace " + confirm.path + "?"))
        .child(button(t, "confirm", discard ? "Discard and open" : "Replace file",
          cx => this.job(cx, cx => this.apply(confirm, cx)))));
    }
    const query = this.input.value().toLowerCase();
    const hits = this.entries.filter(item => (this.mode === "save" && item.dir) ||
      item.name.toLowerCase().includes(query));
    const offset = 40 * this.page;
    const rows = v_flex().id("script-list").flex_1().min_h(0).overflow_y_scrollbar();
    hits.slice(offset, offset + 40).forEach((entry, i) => {
      rows.child(h_flex().items_center().gap(7).id("file-" + i).h(26).flex_none().rounded(4).px(7).py(4)
        .cursor_pointer().hover(s => s.bg(t.raised)).on_click((_,cx) => {
          if (e.busy) return;
          if (entry.dir) this.browse(absolute(entry.name, this.folder), cx,
            this.mode === "save" ? this.input.value() : "");
          else {
            this.input.set_value(entry.name);
            if (this.mode === "open") this.choose(cx);
            else this.input.focus();
          }
        }).child(svg(entry.dir ? "mods/files/folder.svg" : "mods/files/file.svg")
          .size(15).flex_none().text_color(t.dim))
        .child(div().flex_1().min_w(0).truncate().child(entry.name)));
    });
    const note = e.error || (e.busy ? "Working…" : this.entries.length === 2000 ?
      "First 2,000 entries · enter a path to open another file" : "");
    return view.child(rows).child(h_flex().flex_none().items_center().gap(6)
      .child(div().flex_1().min_w(0).truncate().tooltip(note)
        .text_color(e.error ? "#e05a56" : t.dim).child(note || "Enter a path or choose a file"))
      .when(offset > 0, el => el.child(button(t, "prev", "Previous", cx => { this.page--; cx.notify(); })))
      .when(offset + 40 < hits.length, el => el.child(button(t, "next", "Next", cx => { this.page++; cx.notify(); }))));
  }
}
