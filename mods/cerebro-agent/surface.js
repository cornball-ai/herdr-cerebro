// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { AgentHistory, readFailure, installOnHost } from "./history.js";
import { pendingInputs } from "./pending.js";
import { View, div } from "gpui-kit";
import { v_flex } from "gpui-base";
import { selected, showing, helper, thread, target, sameTarget, providerName } from "./modes.js";
import { Composer } from "./composer.js";
import { Conversation, messageDraft, composeHint } from "./conversation.js";
import { settings, terminalRows, agents, spaces, focused, theme, run, checking, props, shared, setShared, window, writeTextFile } from "herdr";

// An observed message can be newer than the agent's last status change.
// Use the originating Space, including when the agent was found from another tab.
function noteAgentTime(agent, time) {
  if (!agent?.space || !Number.isFinite(time) || time <= 0) return;
  remember("cerebro.agent-activity", agent.space, time);
  if (agent.pane) remember("cerebro.agent-times", agent.pane, time);
}

function remember(key, id, time) {
  const times = shared(key) || {};
  if (time <= (times[id] || 0)) return;
  times[id] = time;
  const entries = Object.entries(times).sort((a,b) => b[1] - a[1]).slice(0, 512);
  setShared(key, Object.fromEntries(entries));
}

function available() {
  return agents().filter(a => ["codex","claude","claude-code"].includes(providerName(a.app || a.program?.key)));
}

export default class AgentChat extends View {
  init(_, cx) {
    this.view = new Conversation(true);
    this.error = "";
    this.drafts = new Map();
    this.reset();
    this.draft = messageDraft(cx, "Message agent");
    this.draft.on("change", (_, cx) => {
      this.tools?.changed(this.draftKey, this.draft, cx);
      if (this.draftKey) this.saveDraft();
      cx.notify();
    });
    if (checking()) return;
    this.tools=new Composer(cx,helper,key=>this.draftKey===key && this.pin && this.sameThread(this.pin));
    this.draft.on("paste_other", (_, cx) => this.tools.paste(this.composer(), cx));
    this.surface = props()?.surface;
    this.dock = !!props()?.dock;
    if (this.dock) {
      cx.timer.every(1800, cx => {
        if (!this.active()) return;
        if (this.pin && this.session) {
          if (sameTarget(this.pin) || !target(this.pin.address)) return;
        }
        if (this.loading) return;
        this.key = null;
        cx.notify();
      });
      return;
    }
    cx.timer.every(135, cx => {
      if (!this.pin || !this.session || !this.active() || window()?.visible === false ||
          focused()?.tab !== this.tab || this.anchoring === this.pin) return;
      this.view.track(cx);
      if (this.loading === this.pin || (this.pageError && !this.view.intent)) return;
      const step = this.view.pageStep(this.history);
      if (step) this.read(cx,step);
    });
    cx.timer.every(600, cx => this.updateQueue(cx));
    cx.timer.every(2800, cx => {
      // A remote terminal can attach after the stack has already switched.
      if (this.surface && showing() === this.surface && !this.pin) {
        const agent = selected();
        if (agent && agent.key === this.key && target(agent.address)) this.select(agent, cx);
        return;
      }
      this.read(cx);
    });
  }
  updateQueue(cx) {
    const pin = this.pin;
    let next = [];
    if (pin?.provider === "codex" && window()?.visible !== false &&
        this.sameThread(pin) && this.session === pin.source) {
      const total = terminalRows(pin.address, 0, 0)?.total;
      if (total) {
        const sample = terminalRows(pin.address, Math.max(0, total - 32), 32);
        if (sample?.total === total) {
          const lines = sample.rows.map(row => row.cells.map(c => c.text || " ").join(""));
          next = pendingInputs(lines, this.session);
        }
      }
    }
    if (JSON.stringify(this.pending) === JSON.stringify(next)) return;
    this.pending = next;
    cx.notify();
  }
  pendingBar(t) {
    const playback = this.playbackBar(t);
    if (!this.pending.length || !this.sameThread(this.pin)) return playback;
    return v_flex().gap(4).when(!!playback, el => el.child(playback))
      .child(v_flex().id("agent-pending").max_h(138).overflow_y_scrollbar()
        .gap(4).px(10).py(7).rounded(9).bg(t.raised)
        .children(this.pending.map(section => v_flex().gap(3)
          .child(div().text_size(12).font_semibold().text_color(t.accent).child(section.label))
          .children(section.messages.map(message =>
            div().text_size(13).text_color(t.foreground).child("↳ " + message))))));
  }
  active() {
    if (this.dock) return selected()?.key === this.key;
    return !this.surface || (showing() === this.surface && selected()?.key === this.key);
  }
  bind(cx) {
    const a = selected();
    const key = a?.key || "";
    if (key === this.key) return;
    this.key = key;
    this.reset();
    this.error = "";
    if (!a) return;
    cx.timer.after(1, cx => {
      if (key === this.key && this.active()) this.select(a, cx);
    });
  }
  reset() {
    this.saveDraft();
    this.setup = null;
    this.tools?.resetEmoji();
    this.pending = [];
    this.draftKey = "";
    this.draft?.set_value("");
    this.notice = "";
    this.history = new AgentHistory();
    this.view.following = true;
    this.view.anchor = null;
    this.view.armed = this.view.waiting = this.view.intent = false;
    this.pageError = "";
    this.agent = null; this.pin = null; this.session = ""; this.rows = [];
  }
  select(agent, cx) {
    this.setup = null;
    this.pending = [];
    const pin = target(agent.address);
    if (!pin) {
      this.error = agent.app === "codex" || agent.program?.key === "codex"
        ? "Show Thread ID first in Codex /statusline, then reopen Chat."
        : "Open the agent terminal first, then try again.";
    } else {
      this.pin = { ...pin, identity:JSON.stringify(pin), space:focused()?.space, tab:focused()?.tab };
      this.tab = focused()?.tab; this.agent = agent; this.error = "";
      this.session = pin.provider === "codex" ? pin.source : "";
      if (this.session) this.restore();
      if (!this.dock || !this.session) this.read(cx);
    }
    cx.notify();
  }
  timeline() {
    return {scope:this.draftKey, zoom:settings().zoom,
      latest:(this.history.newer || this.view.waiting) && (cx => this.read(cx,2))};
  }
  read(cx, step = 0) {
    if (this.setup) return;
    if (!this.active() || this.loading === this.pin || focused()?.tab !== this.tab) return;
    if (!this.pin) return;
    const pin = this.pin;
    if (this.surface && !sameTarget(pin)) {
      if (!target(pin.address)) {
        this.error = "Waiting for the thread ID. Check the agent in Terminal.";
        cx.notify();
        return;
      }
      this.key = null;
      cx.notify();
      return;
    }
    const paging = step === 1 || step === -1;
    const cursor = step === 1 ? this.history.more : this.history.newer;
    if (paging && !cursor) return;
    const observed = selected();
    const current = () => this.sameThread(pin);
    this.loading = pin;
    cx.spawn(async cx => {
      try {
        if (!current()) throw Error("The terminal changed. Choose the agent again.");
        const result = paging ?
          await helper(["--thread",pin.machine,pin.provider,pin.source,this.session,cursor]) :
          await thread(pin, this.session);
        if (this.pin !== pin || !this.active()) return;
        if (!current() || result.error) throw Error(result.error || "The terminal changed.");
        this.error = "";
        if (paging) {
          const anchor = this.rows.at(step === 1 ? 0 : -1)?.rowId;
          this.rows = this.history.apply(result,step);
          this.pageError = "";
          this.anchoring = pin;
          this.view.anchor = anchor;
          this.view.following = false;
          this.view.hovered = this.view.expanded = null;
          cx.notify();
          await cx.sleep(90);
          if (!current()) return;
          const row = this.view.eventRows?.get(anchor);
          if (row !== undefined) this.view.scroll.scroll_to_item(row);
          // Preserve a wheel event that arrived during the request. An
          // invisible tool-only page needs another read to reach the text.
          if (step === 1 && !result.rows.length && this.history.more) this.view.scrolled();
          cx.notify();
          await cx.sleep(90);
          return;
        }
        for (let i = result.rows.length - 1; i >= 0; i--) {
          const time = result.rows[i].time;
          const ms = typeof time === "number" ? time : time && Date.parse(time);
          if (ms > 0) { noteAgentTime(this.agent, ms); break; }
        }
        // Poll the head for activity, but keep the reader's window stable.
        const changed = result.end ? this.history.end !== result.end :
          JSON.stringify(result.rows) !== JSON.stringify(this.rows);
        if (!step && (this.history.newer || (this.rows.length && !this.dock && this.view.away()))) {
          if (changed) this.view.waiting = true;
          return;
        }
        const moved = step === 2 || (changed && !this.dock && this.view.arriving(this.rows,result.rows));
        if (changed || step === 2) {
          this.rows = this.history.apply(result,step);
          this.pageError = "";
          if (step === 2) this.view.following = true;
          if (moved) this.view.intent = false;
        }
        this.session = result.session;
        this.restore();
        cx.notify();
        if (moved && this.rows.length) {
          await cx.sleep(100);
          if (current() && (step === 2 || !this.view.intent)) this.view.scrollToEnd();
        }
        if (this.surface && current() && !this.view.waiting && !this.view.away() && window()?.active &&
            window()?.visible !== false && this.rows.at(-1)?.bot) {
          // Stock Herdr only acknowledges visible terminals. Remember this
          // turn locally when its reply was actually displayed in Chat.
          const a = selected();
          if (a?.status === "done" && a.since && a.since === observed?.since &&
              a.seq === observed.seq) remember("cerebro.read-finals", a.pane, a.since);
        }
      } catch (e) {
        if (this.pin === pin && this.active()) {
          readFailure(this, e, current(), paging);
        }
      } finally {
        if (this.anchoring === pin) this.anchoring = null;
        if (this.loading === pin) this.loading = null;
        cx.notify();
      }
    });
  }
  sameThread(pin) {
    return this.pin === pin && this.active() && focused()?.tab === this.tab && sameTarget(pin);
  }
  saveDraft() {
    if (!this.draftKey || !this.draft) return;
    const text = this.draft.value();
    if (text) this.drafts.set(this.draftKey, text);
    else this.drafts.delete(this.draftKey);
  }
  restore() {
    const id = this.pin.identity + this.session;
    if (this.draftKey === id) return;
    this.tools?.resetEmoji();
    this.draftKey = id;
    this.draft.set_value(this.drafts.get(id) || "");
  }
  send(cx) {
    const pin = this.pin, text = this.draft.value(), key = this.draftKey;
    const attachment=this.tools.file(key);
    if (this.sending || this.tools.busy || (!text.trim() && !attachment) || !key) return;
    const current = () => this.draftKey === key && this.sameThread(pin);
    if (!current()) {
      this.notice = "The terminal changed. Check Terminal before retrying.";
      cx.notify(); return;
    }
    const owner = this.agent;
    const data = {pin:{...pin, session:this.session}, text, file:attachment};
    this.sending = key; this.notice = ""; cx.notify();
    cx.spawn(async cx => {
      try {
        const file = await helper(["--ticket"]);
        if (!current()) throw Error("Agent changed. Send cancelled.");
        await writeTextFile(file.dir + "/" + file.id + ".draft", JSON.stringify(data), null);
        if (!current()) throw Error("Agent changed. Send cancelled.");
        const reply = await helper(["--compose", file.id], attachment ? 300000 : 95000);
        if (!reply.sent) throw Error("Check Terminal before retrying.");
        this.tools.clear(key,attachment,cx);
        noteAgentTime(owner, Date.now());
        if (this.drafts.get(key) === text) this.drafts.delete(key);
        if (this.draftKey === key) {
          if (this.draft.value() === text) this.draft.set_value("");
          this.notice = "Sent to terminal";
          if (current()) {
            this.draft.focus();
            if (!this.dock) this.updateQueue(cx);
          }
          cx.timer.after(1900, cx => {
            if (this.notice === "Sent to terminal") { this.notice = ""; cx.notify(); }
          });
        }
      } catch (e) {
        if (this.draftKey === key) this.notice = e.message || "Check Terminal before retrying.";
      } finally { this.sending = ""; cx.notify(); }
    });
  }
  actions(row) {
    const controls = this.voice(row);
    if (this.pin?.machine && this.session && row.point && !row.tool && !row.locked)
      controls.branch = (item,cx) => this.branch(item,cx);
    return controls;
  }
  branch(item, cx) {
    const agent = this.agent, pin = this.pin, session = this.session;
    if (!pin?.machine || !this.sameThread(pin) || this.branching || !this.rows.includes(item)) return;
    this.branching = true;
    this.notice = "Opening branch…"; cx.notify();
    cx.spawn(async cx => {
      try {
        const plan = await helper(["--branch",JSON.stringify({...pin,session,point:item.point})],22000);
        if (!this.sameThread(pin) || this.session !== session || plan.machine !== pin.machine ||
            !spaces().some(s => s.active && s.id === agent.space && s.machine === pin.machine))
          throw Error("The selected agent changed. Branch cancelled.");
        run("tab.new", {space:agent.space, folder:plan.folder, argv:plan.argv, focus:true,
          name:(agent.tab_name || agent.app) + " branch"});
        this.notice = "";
      } catch (e) {
        if (this.pin === pin) this.notice = e.message || "Check Terminal.";
      } finally { this.branching = false; cx.notify(); }
    });
  }
  voice(row) {
    if (window()?.platform !== "linux" || !this.pin?.machine || !this.session || !row.bot || row.tool) return {};
    if (!this.playback) return {play:(item,cx) => this.play(item,cx),
      playHint:row.clipped ? "Read excerpt on " + this.pin.machine : "Read aloud on " + this.pin.machine};
    if (row.text !== this.playback.text || row.time !== this.playback.time) return {};
    return {silence:(_,cx) => this.silence(cx)};
  }
  silence(cx) {
    const job = this.playback;
    if (!job || job.cancel) return;
    job.cancel = true; cx.notify();
    if (job.started) cx.spawn(async cx => {
      try { await helper(["--silence", job.id]); }
      catch (_) { if (this.playback === job) job.cancel = false; }
      finally { cx.notify(); }
    });
  }
  playbackBar(t) {
    if (!this.playback) return null;
    return this.view.button("stop-audio", this.playback.cancel ? "Stopping…" : "Stop reading aloud",
      (_, cx) => this.silence(cx), t);
  }
  play(row, cx) {
    const pin = this.pin, session = this.session;
    if (this.playback || !this.sameThread(pin) || !pin.machine) return;
    const job = this.playback = {text:row.text, time:row.time};
    this.notice = ""; cx.notify();
    cx.spawn(async cx => {
      try {
        const file = await helper(["--ticket"]);
        if (job.cancel || !this.sameThread(pin) || session !== this.session) return;
        job.id = file.id;
        await writeTextFile(file.dir + "/" + file.id + ".draft",
          JSON.stringify({pin:{...pin,session},text:row.text,time:row.time,point:row.point}), null);
        if (job.cancel || !this.sameThread(pin) || session !== this.session) return;
        job.started = true;
        await helper(["--speak", file.id], 580000);
      } catch (e) {
        if (!job.cancel && this.pin === pin) this.notice = e.message || "Speech unavailable.";
      } finally {
        this.playback = null; cx.notify();
      }
    });
  }
  composer() {
    if (window()?.platform === "windows") return null;
    return this.draftKey && {tools:this.tools, key:this.draftKey, upload:!!this.pin?.machine, input:this.draft, sending:!!this.sending,
      submit:(_, cx) => this.send(cx),
      resize:this.dock && ((size, cx) => {
        const px = Math.max(82, Math.ceil(size.height));
        if (this.height === px) return;
        this.height = px;
        run("layout.resize", {id:"cerebro-compose", px});
      })};
  }
  picker(t) {
    const list = available();
    return v_flex().flex_1().min_h(0).p(22).gap(9).overflow_y_scrollbar()
      .children(list.map(a => this.view.button(a.address,
        [a.space_name, a.tab_name, a.app || a.program?.name, a.address].join("   ·   "),
        (_, cx) => this.select(a, cx), t)))
      .when(!list.length, el => el.child("No attached Claude or Codex agents."));
  }
  setupView(t) {
    const offer = this.setup;
    const machine = offer.pin.machine;
    return v_flex().p(20).gap(12).text_color(t.foreground)
      .child(div().text_size(17).font_semibold().child("Set up Agent Chat on " + machine))
      .child("Herdr cannot find chat-observer. Install chat-observer and chat-branch in ~/.local/bin on " +
        machine + "? This requires Linux x86-64 and keeps existing files.")
      .when(!!offer.message, el => el.child(div().text_color(t.muted).child(offer.message)))
      .when(offer.busy, el => el.child("Checking both tools on " + machine + "…"))
      .when(!offer.busy, el => el
        .child(this.view.button("install-host", "Install on " + machine,
          (_,cx) => cx.spawn(cx => installOnHost(this,offer,helper,cx)), t, true))
        .child(this.view.button("retry-host", "Check again", (_,cx) => {
          if (this.setup !== offer || offer.busy) return;
          this.setup = null;
          this.read(cx);
          cx.notify();
        }, t)))
      .when(!this.surface, el => el.child(this.view.button("back", "Agents",
        (_,cx) => { this.reset(); cx.notify(); }, t)));
  }
  render(cx) {
    const t = theme();
    const hint = window()?.platform === "windows" ? "Use Terminal to reply on Windows." : composeHint;
    if (this.dock) {
      this.bind(cx);
      const composer = this.composer();
      return this.view.footer(t, {composer, status:this.error || this.notice ||
        (this.sending ? "Waiting for Herdr…" : composer ? composeHint : "Checking agent…")});
    }
    if (this.surface) {
      if (showing() !== this.surface) return v_flex();
      this.bind(cx);
      if (this.setup) return this.setupView(t);
      if (this.error && !this.pin) {
        return v_flex().p(20).gap(12).text_color(t.foreground).child(this.error)
          .child(this.view.button("retry-thread", "Check session again", (_, cx) => {
            this.key = null; cx.notify();
          }, t));
      }
      return this.view.render(t, {
        inline:true, title:"Chat", accessory:this.pendingBar(t),
        capabilities:row => this.actions(row), actions:[], items:this.rows,
        ...this.timeline(),
        empty:this.error || (this.loading || !this.pin ? "Opening thread…" : "No messages yet."),
        composer:selected()?.status !== "blocked" && this.composer(),
        status:selected()?.status === "blocked" ? "Needs input. Use Review in Terminal above." : this.pageError || this.notice || this.error || (this.sending ? "Waiting for Herdr…" :
          this.draftKey ? hint : "Checking agent…")
      });
    }
    if (this.setup) return this.setupView(t);
    const actions = [];
    if (this.pin) {
      actions.push(this.view.button("back", "Agents", (_, cx) => { this.reset(); cx.notify(); }, t));
      actions.push(this.view.button("terminal", "Go to terminal",
        () => run("pane.focus", {pane:this.agent.pane}), t));
    }
    return this.view.render(t, {
      title: this.pin ? (this.pin.provider === "codex" ? "Codex" : "Claude") : "Agent Chat",
      subtitle: this.pin ? this.agent.space_name + " / " + this.agent.tab_name :
        this.error || "Select an attached Claude or Codex terminal.",
      actions, accessory:this.pendingBar(t), capabilities:row => this.actions(row),
      items: this.rows, ...this.timeline(),
      body: this.pin ? null : this.picker(t),
      empty: this.loading ? "Opening thread…" : "No messages yet.",
      composer: this.composer(), status: this.pin && (this.pageError || this.error || this.notice || hint)
    });
  }
}
