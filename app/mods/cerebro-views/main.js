// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { run, theme, checking, nextCommand, panes, focused, props, exec, appHome, spaces,
  shared, setShared, notify, openOverlay, closeOverlay } from "herdr";
import { selected, showing, withMode, target, thread, helper, hasDock } from "./modes.js";

import { visibleSpaces, RecentList, selectRow, newSpaceAtHome, MatrixNotice } from "./recent.js";
import { AgentsPanel } from "./panel.js";
import { avatar } from "./avatar.js";

// Pass only Herdr routing IDs. A room pane checks the destination again
// before opening any controls. Shared state never starts a call.
function requestRoom(target, action) {
  const f = focused();
  if (target.pane === f?.pane && target.tab === f.tab && target.space === f.space)
    setShared("cerebro.room-action",{...target,action,at:Date.now()});
}

function verifyDevice(slot) {
  openOverlay({mod:"cerebro-matrix",kind:"dialog",width:880,
    props:{section:"matrix",verify:true,slot}});
}

function roomMenu(t, target) {
  const items = [["threads","Threads"],["find","Find in room"],["info","Room info"],
    ["refresh","Refresh"]];
  return v_flex().w_full().p(5).gap(2).bg(t.background).text_color(t.foreground)
    .children(items.map(([id,label]) => h_flex().id("room-"+id).px(12).h(35).rounded(7)
      .items_center().text_size(14).cursor_pointer().hover(s=>s.bg(t.hover))
      .on_click(()=>{
        closeOverlay(props().overlay);
        requestRoom(target,id);
      }).child(label)));
}

function activate(child) {
  if (showing() !== child) run("layout.select", { stack: "cerebro-surface", child });
}

export default class Views extends View {
  init(_, cx) {
    if (props()?.roomMenu) return;
    if (props()?.agents) { this.sidebar = new AgentsPanel(cx); return; }
    if (props()?.recent) {
      this.sidebar = new RecentList();
      if (!checking()) cx.timer.every(30000, cx => cx.notify());
      return;
    }
    this.modes = {};
    this.sharing = {};
    if (checking()) return;
    // Keep one local badge reader alive even when all room tabs are closed.
    if (props()?.matrix) {
      this.messages = new MatrixNotice();
      cx.timer.after(600, cx => this.activity(cx));
      cx.timer.every(4200, cx => this.activity(cx));
      cx.timer.every(500, cx => {
        const wake = shared("cerebro.call-wake");
        if (!this.polling && (wake !== this.callWake || Date.now() >= (this.nextCall || 0))) {
          this.callWake = wake;
          this.pollCall(cx);
        }
      });
    }
    cx.spawn(async cx => {
      for (;;) {
        const cmd = await nextCommand();
        if (cmd === "new-home") { newSpaceAtHome(cx); continue; }
        if (/^space[1-9]$/.test(cmd)) {
          const row = visibleSpaces()[Number(cmd.slice(-1)) - 1];
          if (row) selectRow(row, cx, true);
          continue;
        }
        if (props()?.agent === false) continue;
        const agent = selected();
        if (cmd !== "toggle" && cmd !== "chat") continue;
        if (!agent) {
          if (cmd === "chat") run("tab.new", { name:"Agent Chat", mod:"cerebro-agent" });
          continue;
        }
        this.choose(agent.key, cmd === "chat" || showing() === "main" ? "chat-surface" : "main");
        cx.notify();
      }
    });
  }
  activity(cx) {
    if (this.reading || Date.now() < (this.retry || 0)) return;
    this.reading = true;
    cx.spawn(async cx => {
      try {
        const r = await exec(appHome() + "/private-room/helper",
          ["--panel","badge","sidebar","activity",""], {timeout:55000});
        if (r.code) throw Error();
        const data = JSON.parse(r.stdout);
        if (data.error || !data.activity) throw Error();
        this.messages.verification(data, shared("cerebro.devices-open"), slot=>{
          notify({title:"Matrix",body:"Device verification requested. Open Verify device.",timeout:7000});
          verifyDevice(slot);
        });
        if (this.verification !== data.verification || this.verifySlot !== data.verifySlot) {
          this.verification = data.verification;
          this.verifySlot = data.verifySlot;
          cx.notify();
        }
        const key = "cerebro.matrix-activity";
        const previous = shared(key) || {};
        if (JSON.stringify(previous) !== JSON.stringify(data.activity))
          setShared(key, data.activity);
        const invites = data.activity["unread-invites"]?.[2]?.unread || 0;
        if (invites > (this.invites || 0))
          notify({title:"Matrix",body:"New invitation. Open Search Matrix rooms.",timeout:5000});
        this.invites = invites;
        this.messages.update(data, notify, closeOverlay);
      } catch (_) { this.retry = Date.now() + 24000; }
      finally { this.reading = false; }
    });
  }
  pollCall(cx) {
    this.polling = true;
    this.nextCall = Date.now() + (this.audio ? 1000 : 2500);
    cx.spawn(async cx => {
      try {
        const r = await exec(appHome() + "/private-room/helper",
          ["--panel","call-bar","sidebar","activity",this.audio?.id || ""], {timeout:4500});
        const data = JSON.parse(r.stdout);
        if (r.code || data.error) throw Error();
        this.contact = Date.now();
        this.updateCall(data.call || null, cx);
      } catch (_) {
        if (this.audio && Date.now() - this.contact > 12000)
          this.updateCall({phase:"ended",message:"Call controls disconnected."},cx);
      } finally { this.polling = false; }
    });
  }
  updateCall(next, cx) {
    if (next?.phase === "incoming" && next.id !== this.audio?.id &&
        Date.now() >= (this.notifyAfter || 0)) {
      this.notifyAfter = Date.now() + 8000;
      notify({title:"Matrix",body:"Incoming audio call. Open the room to answer.",timeout:6000});
    }
    if (next?.phase === "ended") {
      this.callNote = next.message;
      cx.timer.after(6000, cx => { this.callNote = ""; cx.notify(); });
      next = null;
    }
    if (next) this.callNote = "";
    if (JSON.stringify(next) !== JSON.stringify(this.audio) || this.callNote) {
      this.audio = next;
      cx.notify();
    }
  }
  control(op, id, cx) {
    if (!id || this.audio?.id !== id || this.audioPending === "end" ||
        (op !== "end" && op !== "camera-off" && this.audioPending)) return;
    this.audioPending = op;
    const action = op === "camera-on" ? op + "-" + Date.now() : op;
    cx.notify();
    cx.spawn(async cx => {
      try {
        const open = op === "open";
        const r = await exec(appHome() + "/private-room/helper",
          ["--panel",open ? "open-call" : "call-control","sidebar","activity",
            open ? id : action + ":" + id], {timeout:15000});
        const result = JSON.parse(r.stdout);
        if (result.error || r.code) throw Error(result.error);
      } catch (e) {
        notify({title:"Matrix call",body:e.message || "Check the call before retrying.",timeout:5000});
      } finally {
        if (this.audioPending === op) this.audioPending = "";
        this.nextCall = 0;
        cx.notify();
      }
    });
  }
  callBar(t) {
    const a = this.audio;
    const wrap = h_flex().flex_none().items_center().gap(6).text_size(12);
    if (!a) return wrap.child(div().max_w(315).truncate().tooltip(this.callNote).child(this.callNote));
    const button = (op, text, danger=false) => h_flex().id("call-" + op).h(28).flex_none()
      .px(10).rounded(7).items_center().cursor_pointer().accessibility_label(text)
      .bg(danger ? "#ba323d" : t.raised).text_color(danger ? "#ffffff" : t.foreground)
      .hover(s=>s.opacity(0.84)).on_click((_,cx)=>this.control(op,a.id,cx)).child(text);
    const incoming = a.phase === "incoming";
    const phase = incoming ? "Incoming audio" : a.phase === "starting" ? "Connecting…" :
      a.phase === "ringing" ? "Ringing…" : a.phase === "reconnecting" ? "Reconnecting…" :
      !a.peers ? "Waiting" : a.peers > 1 ? (a.peers+1) + " in call" : "In call";
    const mic = a.phase === "connected" ? (a.muted ? " · Muted" : " · Mic on") : "";
    const label = a.message || phase + mic + (a.label ? " · " + a.label : "");
    return wrap.child(div().size(7).rounded(4).bg(a.muted === false ? "#e05a56" : "#37ae88"))
      .child(div().max_w(225).truncate().tooltip(label).child(label))
      .when(incoming, el=>el.child(button("open","Open room")))
      .when(a.camera === true, el=>el.child(button("camera-off","Stop camera",true)))
      .when(a.camera === false && a.phase === "connected" && a.peers > 0,
        el=>el.child(button("camera-on","Share camera")))
      .when(a.phase === "connected", el=>el.child(button(a.muted ? "unmute":"mute",
        ["mute","unmute"].includes(this.audioPending) ? "Updating…" : a.muted ? "Unmute" : "Mute")))
      .when(!incoming, el=>el.child(button("end",this.audioPending === "end" ? "Ending…" : "Hang up",true)));
  }
  choose(key, mode) {
    if (selected()?.key !== key) return;
    this.modes = withMode(this.modes, key, mode);
    this.current = key;
    activate(mode);
  }
  stop(agent, cx) {
    const {key, address} = agent;
    const pin = target(address);
    if (selected()?.key !== key || this.operation?.busy) return;
    const op = this.operation = {key, busy:true, message:"Stopping…"};
    cx.notify();
    cx.spawn(async cx => {
      try {
        if (!pin) throw Error("Show the thread ID in Terminal first.");
        const identity = JSON.stringify(pin);
        const matches = () => selected()?.key === key && identity === JSON.stringify(target(address));
        const session = pin.provider === "codex" ? pin.source : (await thread(pin, "")).session;
        if (!matches()) throw Error("The selected agent changed.");
        const result = await helper(["--stop", JSON.stringify({...pin,session})], 22000);
        op.message = result.message;
      } catch (e) {
        op.message = e.message || "Check Terminal.";
      } finally {
        op.busy = false;
        cx.notify();
        cx.timer.after(8500, cx => {
          if (this.operation === op) { this.operation = null; cx.notify(); }
        });
      }
    });
  }
  share(agent, cx) {
    const { key, address } = agent;
    const pin = target(address);
    if (selected()?.key !== key || this.sharing[key]?.busy) return;
    if (!pin) {
      this.sharing[key] = {message:"Show the thread ID in the terminal first."};
      cx.notify();
      return;
    }
    const identity = JSON.stringify(pin);
    this.sharing[key] = {busy:true, message:"Sharing…", identity};
    cx.notify();
    cx.spawn(async cx => {
      try {
        const session = pin.provider === "codex" ? pin.source : (await thread(pin, "")).session;
        if (selected()?.key !== key || identity !== JSON.stringify(target(address)))
          throw Error("Agent changed. Sharing cancelled.");
        const r = await helper(["--share", JSON.stringify({...pin,session})], 115000);
        this.sharing[key] = {identity, shared:r.shared,
          message:r.shared ? "Shared" : "Check Matrix invitations"};
      } catch (e) {
        this.sharing[key] = {identity, message:e.message || "Check Matrix before retrying."};
      } finally { cx.notify(); }
    });
  }
  render(cx) {
    const t = theme();
    if (props()?.roomMenu) return roomMenu(t,props().roomMenu);
    if (this.sidebar) return this.sidebar.render(t);
    const a = props()?.agent === false ? null : selected();
    const key = a?.key || "";
    if (this.current !== key) {
      this.current = key;
      const live = new Set(panes().map(p => p.pane));
      for (const k of Object.keys(this.modes)) {
        if (!live.has(JSON.parse(k)[2])) delete this.modes[k];
      }
      for (const k of Object.keys(this.sharing)) {
        if (!live.has(JSON.parse(k)[2])) delete this.sharing[k];
      }
      const desired = this.modes[key] || "main";
      if (showing() !== desired) activate(desired);
    }
    const dock = hasDock();
    const compose = !!a && showing() === "main" && !!this.compose;
    if (dock && this.dock !== compose) {
      this.dock = compose;
      run(compose ? "layout.show" : "layout.hide", {id:"cerebro-compose"});
    }
    const row = h_flex().size_full().items_center().gap(4).px(10)
      .bg(t.background).text_color(t.foreground).border_b_1().border_color(t.border);
    if (this.verifySlot && (this.verification || this.reminderHidden!==this.verifySlot)) {
      const slot=this.verifySlot;
      row.child(h_flex().id("verify").flex_none().h(28).px(10).items_center().rounded(7)
        .bg(t.solid).text_color(t.solid_foreground).text_size(13).font_medium()
        .cursor_pointer().hover(s=>s.opacity(0.85)).child("Verify device")
        .on_click(()=>verifyDevice(slot)));
      if (!this.verification)
        row.child(h_flex().id("verify-later").flex_none().size(26).items_center().justify_center()
          .rounded(6).cursor_pointer().text_color(t.muted).child("×")
          .accessibility_label("Remind me next session").tooltip("Remind me next session")
          .hover(s=>s.bg(t.hover)).on_click((_,cx)=>{ this.reminderHidden=slot; cx.notify(); }));
    }
    // The Cerebro bar replaces Herdr's lone pane header. Retain its split
    // controls even while a Script, Matrix room or second terminal has focus.
    const active = focused();
    const p = panes().find(p => p.pane === active?.pane && p.tab === active.tab);
    const split = (direction, tip) => div().id("split-" + direction).size(28).flex_none()
      .flex().items_center().justify_center().rounded(6).cursor_pointer()
      .accessibility_label(tip).tooltip(tip).text_color(t.muted)
      .hover(s => s.bg(t.hover).text_color(t.foreground))
      .on_click((_, cx) => {
        cx.stop_propagation();
        if (p && focused()?.pane === p.pane) run("pane.split", {direction, pane:p.pane});
      }).child(svg("mods/pane/split-" + direction + ".svg").size(16));
    const splits = el => el.child(split("right", "Split right · Ctrl+Shift+O"))
      .child(split("down", "Split down · Ctrl+Shift+E"));
    if (p?.mod === "cerebro-direct" && props()?.matrix) {
      const {space,tab,pane} = active;
      const target = {space,tab,pane};
      const room = shared("cerebro.matrix-activity")?.[space]?.[2];
      const name = spaces().find(s=>s.id===space && s.machine===null)?.name || "Chat";
      const state = shared("cerebro.room-tools");
      const available = state?.pane===pane && state.tab===tab && state.call;
      const icon = (id,label,body,click,enabled=true) => h_flex().id(id).size(30).rounded(7)
        .flex_none().items_center().justify_center().tooltip(label).accessibility_label(label)
        .text_color(t.foreground).when(!enabled,el=>el.opacity(0.38))
        .when(enabled,el=>el.cursor_pointer().hover(s=>s.bg(t.hover))
          .on_click((_,cx)=>{cx.stop_propagation();click();})).child(body);
      const dial = (id,label,can=available) => icon(id,can ? label : "Call unavailable",
        svg("mods/cerebro-views/"+id+".svg").size(18),()=>requestRoom(target,id),!!can);
      return row.child(h_flex().id("room-title").min_w(0).items_center().gap(9)
          .cursor_pointer().tooltip("Room info").accessibility_label("Room info")
          .on_click(()=>requestRoom(target,"info"))
          .child(avatar({name,room:room || {}},t,t.solid,26))
          .child(div().min_w(0).truncate().text_size(15).font_semibold().child(name)))
        .child(div().flex_1().min_w(0))
        .when(!!(this.audio || this.callNote),el=>el.child(this.callBar(t)))
        .when(!this.audio,el=>el.child(dial("camera","Video call · Camera starts off",available && state.camera))
          .child(dial("call","Audio call · Starts muted")))
        .when(true,splits)
        .child(icon("room-menu","More room actions",div().text_size(16).child("•••"),
          ()=>openOverlay({mod:"cerebro-views",kind:"popup",width:204,props:{roomMenu:target}})));
    }
    if (!a) {
      const name = p?.mod === "replide" ? "Script editor" :
        p?.name || (p?.mod === "cerebro-direct" ? "Matrix" :
        p?.mod === "cerebro-agent" ? "Agent Chat" : p?.program?.name || p?.title || "Terminal");
      return row.child(div().min_w(0).truncate().text_size(13).font_medium().child(name))
        .child(div().flex_1().min_w(0).ml(8).truncate().text_size(12).text_color(t.dim)
          .child(p?.cwd || ""))
        .when(props()?.replide && p?.terminal && !p.status && !p.program?.agent && !focused()?.shown &&
          !panes().some(q => q.tab === p.tab && q.mod === "replide"), el => el.child(
          h_flex().id("script").flex_none().h(28).px(12).rounded(7).cursor_pointer()
            .bg(t.border).text_size(13).font_medium().tooltip("Open a script above this console")
            .hover(s => s.opacity(0.84)).on_click(() => run("mod.open", {name:"replide"})).child("Script")))
        .when(!!(this.audio || this.callNote), el=>el.child(this.callBar(t)))
        .when(!!p, splits);
    }
    const current = showing();
    const choice = (id, label, tip, click, active = current === id) => {
      return h_flex().id("view-" + id).flex_none().h(28).rounded(7).px(12)
        .items_center().text_size(13).font_medium().accessibility_label(label).tooltip(tip)
        .bg(active ? t.solid : t.background).text_color(active ? t.solid_foreground : t.foreground)
        .when(!active || !!click, el => el.cursor_pointer().hover(s => active ? s.opacity(0.84) : s.bg(t.hover))
          .on_click(click || (() => this.choose(key, id)))).child(label);
    };
    const share = this.sharing[key];
    const feedback = this.operation?.key === key ? this.operation.message : "";
    const message = share && (!share.identity || share.identity === JSON.stringify(target(a.address)))
      ? share.message : "";
    return row.child(choice("main", "Terminal", "Terminal  ·  Ctrl+Shift+Space"))
      .child(choice("chat-surface", "Chat", "Chat  ·  Ctrl+Shift+Space"))
      .when(!!props()?.matrix, el => el.child(choice("matrix", "Matrix",
        "Share new messages in an encrypted room. Approved devices may direct this agent.",
        (_, cx) => this.share(a, cx), !!message && !!share?.shared)))
      .child(div().flex_1().min_w(0).ml(8).truncate().text_size(12).text_color(t.muted)
        .when(!!(feedback || message), el => el.tooltip(feedback || message).child(feedback || message)))
      .when(!!(this.audio || this.callNote), el=>el.child(this.callBar(t)))
      .when(a.status === "working", el => el.child(choice("stop", "Stop",
        "Ask Herdr to stop the current turn", (_, cx) => this.stop(a, cx))))
      .when(a.status === "blocked" && current === "chat-surface",
        el => el.child(choice("review", "Review in Terminal", "Read and answer the original prompt",
          () => this.choose(key, "main"))))
      .when(dock && current === "main", el => el.child(choice("compose", "Compose",
        "Show or hide the agent message box in Terminal", (_, cx) => {
          if (selected()?.key === key) { this.compose = !this.compose; cx.notify(); }
        }, !!this.compose)))
      .when(a.status === "working", el => el.child(svg("mods/workspace-chrome/spinner.svg")
        .size(13).text_color(t.working).spin(900)))
      .when(a.status === "blocked", el => el.child(div().text_size(12)
        .text_color(t.blocked).child("Needs input")))
      .when(!!p && current === "main", splits);
  }
}
