// SPDX-License-Identifier: Apache-2.0
// Space marks and context menus adapted from Herdr App 0.1.21, sheet-side/spaces.js.
// Cerebro changes by cornball.ai, 2026. One local order across all connected machines.

import { conversationTitle } from "./title.js";
import { helperPath } from "./desktop.js";
import { avatar, EMOJI } from "./avatar.js";
import { div, svg } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { layout, layoutOptions, shared, setShared, run, openOverlay, spaces, checking, agents,
  panes, terminals, home, exec, notify, appHome, readTextFile, writeTextFile } from "herdr";

export class MatrixNotice {
  // Polling and subsequent emoji steps must never reopen a dismissed dialog.
  verification({ incoming, verification, verifySlot }, visible, show) {
    if (!incoming || !verifySlot || !verification || this.shown === verification) return;
    if (visible && Math.abs(Date.now() - visible.at) < 3000) {
      // A request on a different account can open after this page closes.
      if (visible.slot === verifySlot) this.shown = verification;
      return;
    }
    this.shown = verification;
    show(verifySlot);
  }

  update({ unread, activity }, post, close) {
    // Every unread room has one handle, even if it also has an open tab.
    // A read in one room can cancel out an arrival in another in the total.
    const rooms = new Map();
    let arrived = unread > (this.count || 0);
    for (const [id, [time, , info]] of Object.entries(activity)) {
      if (!id.startsWith("unread-") || id === "unread-invites" || !info?.unread) continue;
      const previous = this.rooms?.get(id);
      if (!previous || time > previous.time || info.unread > previous.count) arrived = true;
      rooms.set(id, { time, count:info.unread });
    }
    this.rooms = rooms;
    if (!arrived && this.count === unread) return;
    this.count = unread;
    // Only touch our own message toast. Keep calls and invites independent.
    const visible = this.id && Date.now() < this.expires;
    // A system notification can outlive the five-second in-app overlay.
    if (this.id) close(this.id);
    this.id = null;
    if (!unread || (!arrived && !visible)) return;
    this.id = post({title:"Matrix",body:unread + " unread message" +
      (unread === 1 ? "" : "s"),timeout:5000});
    this.expires = Date.now() + 5000;
  }
}

// Same order for the rows and their shortcuts. Agent 'since' is an epoch time;
// Herdr's seq and Matrix's sync stamp are not clocks and cannot be compared.
export function withReports(previous, reports) {
  let times = previous;
  for (const {space, since} of reports) {
    if (!space || !Number.isFinite(since) || since <= (times[space] || 0)) continue;
    if (times === previous) times = {...previous};
    times[space] = since;
  }
  return times;
}

// Core can use the same terminal ID on two machines. Match the full
// address from panes(), and ignore timestamps from ahead of this clock.
export function terminalReports(rows, allPanes, sessions, now=Date.now()) {
  const starts=new Map(sessions.map(t=>[t.address,t.created_ms]));
  const opened=new Map();
  for (const {tab,terminal} of allPanes) {
    const at=terminal && starts.get(terminal);
    if (Number.isFinite(at) && at<=now && at>(opened.get(tab) || 0)) opened.set(tab,at);
  }
  const rooms=new Set(allPanes.filter(p=>p.mod==="cerebro-direct").map(p=>p.tab));
  const reports=[];
  for (const {id,tabs=[]} of rows) {
    // Never date a Matrix room by the temporary shell used to open it.
    if (tabs.some(t=>rooms.has(t.id) || t.name==="Opening chat")) continue;
    const since=Math.max(0,...tabs.map(t=>opened.get(t.id) || 0));
    if (since) reports.push({space:id,since});
  }
  return reports;
}

// Build the same set of possible destinations for both lists. In Spaces,
// combine their badges and choose the highest priority destination.
export function sidebarRows(rows, reports, allPanes, matrix, observed, agentTimes, conversations,
                            pins = {}, read = {}, work = {}) {
  const now=work.now ?? Date.now();
  const scripts=work.scripts || {};
  const recent = at => at>0 && now-at<5*60*1000;
  const bySpace = new Map();
  for (const a of reports) {
    if (!a.space || !a.pane) continue;
    if (!bySpace.has(a.space)) bySpace.set(a.space, []);
    bySpace.get(a.space).push(a);
  }
  const byPane = new Map(allPanes.map(p => [p.pane,p]));
  const rooms = new Map(allPanes.filter(p => p.mod === "cerebro-direct").map(p => [p.tab,p]));
  const visible = new Set();
  const result = [];
  for (const w of rows) {
    const people = bySpace.get(w.id) || [];
    const [last = 0, stamp = 0, info = {}] = matrix[w.id] || [];
    const tabs = w.tabs || [];
    // Adopted tabs can reuse a terminal-derived ID in a later Core.
    const savedAt = tab => {
      const at=scripts[tab];
      if (!Number.isFinite(at) || at>now) return 0;
      return tab.includes("adopt:tb:") && at<observed[w.id] ? 0 : at;
    };
    const chat = w.machine ? null : tabs.find(t => rooms.has(t.id) && (!info.tab || t.id === info.tab));
    const seen = a => a.status === "done" && a.since && read[a.pane] === a.since;
    const members = people.map(a => ({
      kind:"agent", pane:a.pane, tab:a.tab, address:a.address, agent:a,
      program:a.program || (a.app ? {name:a.app} : null),
      time:Math.max(a.since || 0, agentTimes[a.pane] || 0),
      unread:Number(a.status === "done" && !seen(a)), status:seen(a) ? "idle" : a.status, pinned:!!a.pinned
    }));
    if (chat) {
      if (info.handle) visible.add(info.handle);
      members.push({kind:"room", pane:rooms.get(chat.id).pane, tab:chat.id,
        time:last, stamp, room:info, unread:info.unread || 0, pinned:!!pins["room-" + chat.id],
        status:info.typing ? "typing" : null});
    }
    if (conversations && members.length) {
      for (const member of members) {
        const a = member.agent;
        const tab = tabs.find(t => t.id === member.tab);
        const named = tab?.named ? tab.name : a?.tab_name && !/^\d+$/.test(a.tab_name) ? a.tab_name : "";
        // The generic Matrix tab is called Chat. Prefer the actual room name.
        const name = a ? conversationTitle(tab, a, byPane.get(a.pane)) :
          named && named !== "Chat" ? named : w.name;
        const focused = a ? a.focused : rooms.get(member.tab)?.focused;
        const key = a ? "agent-" + a.pane : "room-" + member.tab;
        const split = a && people.some(other => other.tab === a.tab && other.pane !== a.pane);
        const suffix = split ? a.pane_name || a.address : "";
        const detail = [a || name !== w.name ? w.name : "", suffix].filter(Boolean).join(" · ");
        const saved = a && !member.unread ? savedAt(member.tab) : 0;
        result.push({...w, ...member, key, name, detail, individual:true,
          time:Math.max(member.time,saved), recentScript:recent(saved),
          active:w.active && !!focused, pinAgent:a});
      }
      continue;
    }
    const priority = m => m.unread ? 4 : m.status === "blocked" ? 3 :
      m.status === "working" || m.status === "typing" ? 2 : m.pinned ? 1 : 0;
    members.sort((a,b) => priority(b) - priority(a) || b.time - a.time);
    const lead = members[0];
    const a = lead?.agent;
    const tab = a && tabs.find(t => t.id === a.tab);
    // A Space can keep a terminal's Done state after the room was read.
    // Only use that fallback when no room or agent supplies its own count.
    const unread = members.reduce((n,m) => n + m.unread, 0) || Number(!members.length && w.status === "done");
    const working = members.some(m => m.status === "working") || w.status === "working";
    const needs = members.some(m => m.status === "blocked") || w.status === "blocked";
    const busy = working || !!(chat && info.typing);
    const saved = Math.max(0,...tabs.map(t=>savedAt(t.id)));
    const time = unread && lead ? lead.time :
      Math.max(last, observed[w.id] || 0, saved, ...members.map(m => m.time));
    const pinKey = chat && members.length === 1 ? "room-" + chat.id : w.id;
    const pinned = !!pins[pinKey] || members.some(m => m.pinned);
    const detail = a && conversationTitle(tab, a, byPane.get(a.pane));
    const dest = (unread || needs || busy) && lead;
    result.push({...w, key:w.id, time, stamp:time === last ? stamp : 0,
      status:lead ? lead.status : w.status, unread, busy, working, needs, recentScript:recent(saved),
      kind:dest?.kind, tab:dest?.tab, pane:dest?.pane, address:dest?.address,
      program:lead?.program, room:lead?.room, detail,
      pinned, pinKey, pinAgent:members.length === 1 ? a : null,
      inherited:members.length > 1 && !pins[pinKey] && pinned});
  }
  // An unopened room gets a temporary row until the reader has a local tab.
  for (const [id, entry] of Object.entries(matrix)) {
    if (!id.startsWith("unread-")) continue;
    const [time,stamp,room] = entry;
    if (!(room?.unread || room?.joined) || !room.handle || visible.has(room.handle)) continue;
    result.push({id,key:id,time,stamp,room,unread:room.unread,name:room.name,pending:room.handle});
  }
  return result.sort((a,b) => b.time - a.time || (b.stamp || 0) - (a.stamp || 0));
}

// Without a folder Herdr follows the current terminal. On a remote core,
// an empty folder can also inherit the server process's working directory.
export function newSpaceAtHome(cx) {
  const machine = spaces().find(s => s.active)?.machine || "";
  if (!machine) return run("space.new", {machine, folder:home()});
  cx.spawn(async () => {
    try {
      const r = await exec("printenv", ["HOME"], {on:machine, timeout:4000});
      const folder = r.stdout.replace(/\r?\n$/, "");
      if (!r.code && /^\/[^\r\n\0]*$/.test(folder))
        return run("space.new", {machine, folder});
    } catch {}
    notify({title:"New Space", body:"Could not read the home folder on " + machine + "."});
  });
}

// Mod commands go to the copies visible after selection. Include the tab
// so a delayed open cannot redirect typing to a different conversation.
function compose(tab) {
  if (tab) run("cerebro-direct.compose:" + tab);
}

function openUnread(handle, cx, keyboard) {
  if (handle === "invitations") return run("mod.open", {name:"cerebro-direct"});
  cx.spawn(async () => {
    try {
      const r = await exec(helperPath(),
        ["--panel","open-unread","sidebar","activity",handle], {timeout:55000});
      const result = !r.code && JSON.parse(r.stdout);
      if (result?.opened) {
        if (keyboard) compose(result.tab);
        return;
      }
    } catch {}
    notify({title:"Matrix", body:"Use Search or run to find this room again."});
  });
}

export function selectRow(w, cx, keyboard = false) {
  if (w.pending) return openUnread(w.pending,cx,keyboard);
  if (!w.pane) {
    run("space.select", {id:w.id});
    // An idle Space reopens its last tab instead of naming a pane.
    if (keyboard && !w.machine) {
      const tab = w.tabs?.find(t => t.active);
      if (tab && panes().some(p => p.tab === tab.id && p.mod === "cerebro-direct"))
        compose(tab.id);
    }
    return;
  }
  const owner = spaces().find(s => s.id === w.id);
  if (!owner?.tabs.some(t => t.id === w.tab)) return;
  const target = panes().find(p => p.tab === w.tab && p.pane === w.pane);
  if (!target) return;
  if (w.kind === "room" ? owner.machine || target.mod !== "cerebro-direct"
                       : target.terminal !== w.address) return;
  run("pane.focus", {pane:w.pane});
  if (keyboard && w.kind === "room") compose(w.tab);
}

function byTime() {
  // Preserve the latest timestamp after a shell closes or an agent exits.
  const key = "cerebro.agent-activity";
  const old = shared(key) || {};
  const rows=spaces(), people=agents(), allPanes=panes();
  const starts=terminalReports(rows,allPanes,terminals());
  const times = withReports(old, [...people,...starts]);
  if (times !== old && !checking()) {
    const saved = Object.entries(times).sort((a,b) => b[1] - a[1]).slice(0, 512);
    if (saved.some(([id,time]) => old[id] !== time)) setShared(key, Object.fromEntries(saved));
  }
  return sidebarRows(rows, people, allPanes, shared("cerebro.matrix-activity") || {},
    times, shared("cerebro.agent-times") || {}, conversations(), shared(PINS) || {},
    shared("cerebro.read-finals") || {}, {scripts:shared("replide.activity")});
}

export const PALETTE = [
  ["ansi6", "Cyan"], ["ansi3", "Yellow"], ["ansi4", "Blue"],
  ["ansi5", "Magenta"], ["ansi2", "Green"], ["ansi1", "Red"],
];
export const DEFAULT_COLOR = PALETTE[0][0];
// A colored square with the space's first letter, or its leading emoji. Theme colors can be
// too pale under a letter, so color names map to one strong color per hue, light and dark alike.
const STRONG = { ansi6: "#1b8a7e", ansi3: "#c8653a", ansi4: "#3f74d9", ansi5: "#7461e0", ansi2: "#2f8f55", ansi1: "#c24f84" };

// The color a space shows: the swatches in its menu use the same one.
const markFill = (t, color) => STRONG[color ?? DEFAULT_COLOR] || colorFill(t, color);
const colorFill = (t, color) => typeof color === "string" && /^#[0-9a-f]{6}$/i.test(color)
  ? color : t[color ?? DEFAULT_COLOR] ?? t[DEFAULT_COLOR];

function sidebar(node) {
  if (!node || node.id === "sidebar") return node;
  for (const child of node.children || []) {
    const found = sidebar(child);
    if (found) return found;
  }
}

function marks(rows) {
  const colors = { ...(shared("space.colors") ?? {}) };
  let changed = false;
  const counts = new Map(PALETTE.map(([token]) => [token, 0]));
  for (const color of Object.values(colors)) if (counts.has(color)) counts.set(color, counts.get(color) + 1);
  for (const p of rows) {
    if (p.pending || colors[p.id] || p.name === "~") continue;
    let color = DEFAULT_COLOR;
    for (const [token, count] of counts) if (count < counts.get(color)) color = token;
    colors[p.id] = color;
    counts.set(color, counts.get(color) + 1);
    changed = true;
  }
  if (changed && !checking()) setShared("space.colors", colors);
  return colors;
}

const PINS = "cerebro.list-pins";
function conversations() { return layoutOptions().chat_list !== "spaces"; }

// Follow Herdr Settings > Look. The compare-and-swap refuses to clobber concurrent edits.
function switchList(_, cx) {
  if (checking()) return;
  const next = conversations() ? "spaces" : "conversations";
  const layoutName = shared("layout") || "cerebro";
  cx.spawn(async cx => {
    try {
      const path = appHome() + "/settings.json";
      const saved = await readTextFile(path);
      const settings = JSON.parse(saved ?? "{}");
      const valid = x => x && typeof x === "object" && !Array.isArray(x);
      if (!valid(settings)) throw Error();
      settings.layouts ??= {};
      if (!valid(settings.layouts)) throw Error();
      settings.layouts[layoutName] ??= {};
      if (!valid(settings.layouts[layoutName])) throw Error();
      settings.layouts[layoutName].chat_list = next;
      await writeTextFile(path, JSON.stringify(settings,null,2) + "\n", saved);
    } catch { run("app.settings", {section:"look"}); }
    cx.notify();
  });
}

function timeLabel(w) {
  if (!w.time) return "";
  const age = Math.max(0, Date.now() - w.time);
  if (!w.unread && (w.status === "working" || w.status === "typing" || w.busy)) {
    const minutes = Math.floor(age / 60000);
    return minutes < 1 ? "<1m" : minutes < 60 ? minutes + "m" : Math.floor(minutes/60) + "h";
  }
  const date = new Date(w.time);
  return date.toDateString() === new Date().toDateString()
    ? (date.getHours()%12 || 12) + ":" + String(date.getMinutes()).padStart(2,"0") +
      (date.getHours() < 12 ? " AM" : " PM")
    : (date.getMonth()+1) + "/" + date.getDate();
}

function row(w, t, narrow, colors, rank, list) {
  const fill = layoutOptions().space_marks === "letter" ? t.solid : markFill(t,colors[w.id]);
  const mark = avatar(w,t,fill,narrow ? 28 : 32);
  const menu = () => openOverlay({mod:"sheet-side",kind:"popup",width:216,height:260,
    props:{menu:"space",space:w.id}});
  const source = w.room?.source || w.program?.name;
  const title = [...new Set([w.name,w.detail,source,w.branch,w.machine || "This computer"])]
    .filter(Boolean).join("  ·  ");
  const label = rank <= 9 ? title + "  ·  Ctrl+" + rank : title;
  const line = h_flex().id("chat-row-" + w.key).items_center().flex_none().rounded(8)
    .h(narrow ? 38 : 46).cursor_pointer().accessibility_label(w.name).tooltip(label)
    .when(w.active, el => el.bg(t.selected))
    .when(!w.active, el => el.hover(s => s.bg(t.hover)))
    .on_hover((over,cx) => {
      if (!over && list.hover !== w.key) return;
      list.hover = over ? w.key : null;
      cx.notify();
    })
    .on_click((_,cx) => selectRow(w,cx)).when(!w.pending, el => el.on_mouse_down("right", menu));
  if (narrow) return h_flex().flex_none().justify_center().child(line.w(36).justify_center().child(mark));
  const unread = w.unread || 0;
  const blocked = w.needs || w.status === "blocked";
  const done = w.status === "done";
  const busy = w.busy || w.status === "working";
  const state = unread ? (done ? "Finished" : "") : w.room?.joined ? "Recently joined" : w.working ? "Working…" : blocked ? "Needs your reply" : w.room?.typing ? "Typing…" :
    busy ? "Working…" : done ? "Finished" : w.status === "idle" && !w.room ? "Idle" : "";
  const branch = w.branch && !["main","master"].includes(w.branch) ? w.branch : "";
  const detail = w.detail || source || branch;
  const subtitle = (w.individual ? [detail, state, w.machine] :
    [w.machine, w.machine && state && detail === source ? "" : detail, state])
    .filter(Boolean).join(" · ");
  const hover = !w.pending && list.hover === w.key;
  const pinKey = w.pinKey || w.key;
  const fromMember = w.inherited && !shared(PINS)?.[pinKey];
  const pinTitle = fromMember ? "Show pinned conversations" : w.pinned ? "Unpin" : "Pin to the top";
  const name = w.name.replace(EMOJI,"").trimStart() || w.name;
  return line.px(7).gap(8).child(mark)
    .child(v_flex().flex_1().min_w(0).gap(2)
      .child(div().truncate().text_color(t.foreground)
        .when(!!unread || done || blocked, el => el.font_semibold()).child(name))
      .when(!!subtitle, el => el.child(div().truncate().text_size(11.5)
        .text_color(blocked ? t.blocked : t.muted).child(subtitle))))
    .child(v_flex().flex_none().items_end().gap(3)
      .when(hover, el => el.child(iconButton(t, "pin-" + w.key,
        fromMember ? "layers" : w.pinned ? "pin-off" : "pin", pinTitle, (ev,cx) => {
          cx.stop_propagation();
          if (fromMember) return switchList(ev,cx);
          const agent = w.pinAgent;
          if (agent) {
            if (agents().some(a => a.pane === agent.pane && a.address === agent.address))
              run("terminal.pin", {terminal:agent.address, pinned:!w.pinned});
            return;
          }
          const pins = {...(shared(PINS) || {})};
          if (w.pinned) delete pins[pinKey];
          else pins[pinKey] = true;
          setShared(PINS, pins);
        })))
      .when(!hover, el => el.child(div().text_color(t.dim).text_size(11).child(timeLabel(w))))
      .when(!hover && (blocked || done || unread > 0), el => el.child(
        h_flex().min_w(16).h(16).px(4).items_center().justify_center().rounded_full()
          .text_color(t.solid_foreground).bg(blocked ? t.blocked : t.solid)
          .text_size(10.5).font_medium().child(unread ? String(unread) : "!"))));
}

const MODE = "cerebro.list-order";
const FOLDS = "cerebro.list-folds";

export function spaceSections(rows, flat, folded, narrow, individual = false) {
  if (flat) return [{members:rows, count:rows.length}];
  const groups = [
    {id:"pinned", label:"Pinned", members:[]},
    {id:"unread", label:"Unread", members:[]},
    {id:"working", label:"Active", members:[]},
    {id:individual ? "chats" : "spaces", label:individual ? "Conversations" : "Spaces", members:[]}
  ];
  // Apply the status to the entire Space. Preserve chronological order in each bucket.
  for (const w of rows) {
    const busy = w.busy || w.status === "working" || w.status === "typing";
    groups[w.unread ? 1 : w.pinned ? 0 : busy || w.recentScript ? 2 : 3].members.push(w);
  }
  return groups.filter(g => g.members.length > 0).map(g => {
    const closed = !narrow && !!folded[g.id];
    const waiting = g.members.filter(w => w.needs || w.status === "blocked").length;
    return {...g, closed, waiting, count:g.members.length, members:closed ? [] : g.members};
  });
}

function visibleSections(narrow) {
  return spaceSections(byTime(), shared(MODE) === "recent", shared(FOLDS) || {}, narrow, conversations());
}

export function visibleSpaces() {
  return visibleSections(isNarrow()).flatMap(g => g.members);
}

export const isNarrow = () => (sidebar(layout())?.size?.px ?? 268) < 160;

export function iconButton(t, id, icon, label, click, size = 15) {
  return h_flex().id(id).size(26).flex_none().rounded(7).justify_center().items_center()
    .cursor_pointer().text_color(t.dim).accessibility_label(label).tooltip(label)
    .hover(s => s.bg(t.hover).text_color(t.foreground)).on_click(click)
    .child(svg("mods/workspace-chrome/" + icon + ".svg").size(size));
}

function heading(t, g) {
  const title = g.label + " (" + g.count + ")";
  const icon = g.closed ? "right" : "down";
  return h_flex().id("space-section-" + g.id).accessibility_label(title)
    .h(26).flex_none().px(8).gap(7).items_center().rounded(7)
    .text_size(11.5).font_medium().text_color(t.dim)
    .child(div().text_color(g.id === "unread" ? t.done : g.id === "working" ? t.working : t.muted).child(g.label))
    .child(String(g.count))
    .when(g.closed && g.waiting > 0, el => el.child(div().truncate().text_color(t.blocked)
      .child(g.waiting + (g.waiting === 1 ? " needs you" : " need you"))))
    .child(div().flex_1())
    .when(g.count > 0, el => el.cursor_pointer().hover(s => s.bg(t.hover))
      .tooltip((g.closed ? "Expand " : "Collapse ") + g.label)
      .on_click(() => setShared(FOLDS, {...(shared(FOLDS) || {}), [g.id]:!g.closed}))
      .child(svg("mods/workspace-chrome/chevron-" + icon + ".svg").size(13)));
}

export class RecentList {
  constructor() { this.scroll = ScrollHandle.new(); }
  render(t) {
    const narrow = isNarrow();
    const sections = visibleSections(narrow);
    const flat = shared(MODE) === "recent";
    const individual = conversations();
    const colors = marks(sections.flatMap(g => g.members));
    const items = [];
    let rank = 0, active = null;
    for (const g of sections) {
      if (!flat && !narrow) items.push(heading(t, g));
      for (const w of g.members) {
        if (w.active) active = [w.key, items.length, narrow];
        items.push(row(w, t, narrow, colors, ++rank, this));
      }
    }
    if (!items.length) items.push(div().px(8).py(12).text_size(12).text_color(t.muted)
      .child(narrow ? "…" : "No conversations yet."));
    const stamp = JSON.stringify(active);
    if (active && this.last !== stamp) this.scroll.scroll_to_item(active[1]);
    this.last = stamp;
    return v_flex().size_full().min_h(0).text_size(13)
      .child(h_flex().flex_none().h(31).px(narrow ? 0 : 12).gap(2).items_center()
        .text_size(11.5).font_medium().text_color(t.dim)
        .when(narrow, el => el.justify_center())
        .when(!narrow, el => el.child(h_flex().id("toggle-conversation-list").pl(4).h(26)
          .flex_1().min_w(0).items_center().gap(4).cursor_pointer()
          .tooltip(individual ? "Group by Space" : "Show individual conversations")
          .hover(s => s.text_color(t.foreground)).on_click(switchList)
          .child(div().truncate().child(individual ? "By conversation" : "By Space"))
          .child(svg("mods/workspace-chrome/chevron-down.svg").size(12)))
          .child(iconButton(t, "spaces-sort", flat ? "clock" : "layers",
            flat ? "Show Pinned, Unread and Active sections" : "Sort all rows by latest activity",
            () => setShared(MODE, flat ? "status" : "recent"))))
        .child(iconButton(t, "new-space", "plus", "New Space in home", (_,cx) => newSpaceAtHome(cx))))
      .child(v_flex().id("recent-list").flex_1().min_h(0).px(narrow ? 0 : 8)
        .overflow_y_scrollbar().mode("hover").track_scroll(this.scroll).children(items));
  }
}
