import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { appHome, knownAgents, machines, pickFolder, pickFiles, readTextFile, run, spaces, theme } from "herdr";
import { contextArgs, launchArgs } from "./launch.js";

export default class NewAgent extends View {
  init(_, cx) {
    const space = spaces().find(s => s.active);
    this.machine = space?.machine ?? null;
    this.folder = InputState.new({value: space?.folder ?? "", placeholder: "Home directory"});
    this.note = InputState.new({placeholder: "Optional notes or conversation summary"});
    this.path = InputState.new({placeholder: "Optional path to AGENTS.md or a vault note"});
    this.agents = [];
    this.refresh(cx);
  }

  refresh(cx) {
    const machine = this.machine;
    const revision = this.revision = (this.revision ?? 0) + 1;
    this.agents = [];
    this.agent = null;
    this.error = null;
    this.loading = true;
    cx.spawn(async cx => {
      try {
        const [found, config] = await Promise.all([
          knownAgents({on: machine}), readTextFile(appHome() + "/programs.json"),
        ]);
        if (revision !== this.revision) return;
        this.entries = JSON.parse(config ?? "{}").programs ?? {};
        this.agents = found.filter(a => a.installed);
      } catch (e) {
        if (revision === this.revision) this.error = String(e);
      } finally {
        if (revision === this.revision) { this.loading = false; cx.notify(); }
      }
    });
  }

  browse(input, picker, cx) {
    cx.spawn(async cx => {
      try {
        const path = await picker();
        if (path) input.set_value(path);
      } catch (e) { this.error = String(e); }
      cx.notify();
    });
  }

  start(cx) {
    if (!this.agent || this.busy) return;
    const agent = this.agent, machine = this.machine;
    const folder = this.folder.value(), path = this.path.value().trim(), note = this.note.value();
    this.error = null;
    this.busy = true;
    cx.notify();
    cx.spawn(async cx => {
      try {
        const parts = [];
        if (path) {
          const file = await readTextFile(path, {on: machine});
          if (file == null) throw new Error("Could not find the context file on the selected machine.");
          parts.push(file);
        }
        if (note.trim()) parts.push(note);
        const args = launchArgs(agent, this.entries[agent.key], machine, folder, parts.join("\n\n"));
        run("space.new", args);
      } catch (e) { this.error = String(e); }
      this.busy = false;
      cx.notify();
    });
  }

  render() {
    const t = theme();
    const label = text => div().pt(10).text_color(t.dim).child(text);
    const field = input => Input.new(input).h(34).px(9).rounded(6).border_1().border_color(t.border);
    const button = (id, text, action, selected = false) => div().id(id).px(9).py(5).rounded(6)
      .bg(selected ? t.selected : t.raised).cursor_pointer().on_click((_, cx) => { if (!this.busy) action(cx); }).child(text);
    const hosts = [null, ...machines().map(m => m.name).filter(Boolean)];
    return v_flex().size_full().min_h(0).p(18).gap(6).overflow_y_scrollbar().bg(t.background).text_color(t.foreground)
      .child(div().text_size(19).font_semibold().child("New agent conversation"))
      .child(label("Machine")).child(h_flex().flex_wrap().gap(5).children(hosts.map((m,i) =>
        button("host-"+i, m ?? "This computer", cx => {
          if (m === this.machine) return;
          this.machine = m; this.folder.set_value(""); this.path.set_value(""); this.refresh(cx); cx.notify();
        }, m === this.machine))))
      .child(label("Bot")).child(h_flex().flex_wrap().gap(5).children(this.agents.map(a =>
        button("bot-"+a.key, a.name, cx => { this.agent = a; cx.notify(); }, this.agent?.key === a.key))))
      .when(!this.agents.length, e => e.child(div().child(this.loading ? "Finding installed agents…" : "No installed agents found.")))
      .child(label("Working directory")).child(field(this.folder))
      .when(!this.machine, e => e.child(button("folder", "Choose folder", cx => this.browse(this.folder, () => pickFolder(), cx))))
      .child(label("Context")).child(field(this.note)).child(field(this.path))
      .when(!this.machine, e => e.child(button("context-file", "Choose file", cx =>
        this.browse(this.path, async () => (await pickFiles())?.[0], cx))))
      .when(this.agent?.key === "codex" && !this.entries?.codex?.contextArgs, e =>
        e.child(div().text_color(t.dim).child("Codex receives selected context as its opening message.")))
      .when(this.agent && !contextArgs(this.agent, this.entries[this.agent.key]), e =>
        e.child(div().text_color(t.dim).child("To pass context, configure contextArgs for this bot in programs.json.")))
      .when(Boolean(this.error), e => e.child(div().child(this.error)))
      .when(Boolean(this.agent), e => e.child(button("start", this.busy ? "Starting…" : "Start conversation", cx => this.start(cx), true)));
  }
}
