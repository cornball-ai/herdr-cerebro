// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Project a single in-flight click onto the latest snapshot. Dropping the
// projection on failure restores the server's count, including other users.
export function reactionItems(items, key, change) {
  if (!items || !change || change.key !== key) return items;
  const index=items.findIndex(row=>row.event===change.target && !row.locked && !row.bot && !row.tool);
  if (index<0) return items;
  const row=items[index], entries=row.reactions || [];
  const current=entries.find(entry=>entry.key===change.emoji);
  if (!!current?.mine===change.enabled) return items;
  const count=(current?.count || 0) + (change.enabled ? 1 : -1);
  const next={...current,key:change.emoji,count,mine:change.enabled};
  const reactions=!current ? [...entries,next] : count>0 ?
    entries.map(entry=>entry===current ? next : entry) : entries.filter(entry=>entry!==current);
  const result=items.slice();
  result[index]={...row,reactions};
  return result;
}

// A successful send can beat the homeserver's history response. Keep the
// latest acknowledgement until we see it there or refresh at the deadline.
export class ReactionEchoes {
  constructor() { this.changes=[]; }
  add(change, now) {
    this.changes=this.changes.filter(c=>now<c.until && (c.key!==change.key ||
      c.target!==change.target || c.emoji!==change.emoji)).slice(-15);
    this.changes.push({...change,until:now+10000});
  }
  expired(now) { return this.changes.some(c=>now>=c.until); }
  merge(items, key, now) {
    this.changes=this.changes.filter(change=>{
      if (now>=change.until) return false;
      if (key!==change.key || !items?.some(row=>row.event===change.target &&
          !row.locked && !row.bot && !row.tool)) return true;
      const next=reactionItems(items,key,change);
      if (next===items) return false;
      items=next;
      return true;
    });
    return items;
  }
}

// Match FluffyChat's room filter. Only m.thread children collapse.
// A quoted reply stays in the room, even if its target has a thread.
export function groupReplies(items, active = null) {
  const topics = new Map(), byId = new Map(), branches = new Map();
  for (const row of items) if (row.event) byId.set(row.event,row);
  for (const row of items) {
    const root = row.thread, parent = byId.get(root);
    if (!root || !row.event || row.locked || row.event === root || parent?.thread) continue;
    if (!topics.has(root)) topics.set(root,[]);
    topics.get(root).push(row);
    branches.set(row,root);
  }
  const earlier = (event, first) => ({
    event, earlier:true, time:first.time, text:"Earlier thread"
  });
  if (active) {
    const root = byId.get(active), children = topics.get(active) || [];
    const opening = root && !root.thread ? root : children.length && earlier(active,children[0]);
    return {items:opening ? [opening,...children] : []};
  }
  const result = [], summaries = new Map();
  for (const row of items) {
    const root = branches.get(row);
    if (root) {
      if (!byId.has(root) && !summaries.has(root)) {
        result.push(earlier(root,row));
        summaries.set(root,topics.get(root));
      }
    } else {
      result.push(row);
      if (topics.has(row.event)) summaries.set(row.event,topics.get(row.event));
    }
  }
  return {items:result,summaries};
}

export function threadSummary(rows) {
  const last = rows.at(-1);
  const who = last.mine ? "You" : last.display || last.sender;
  const text = (last.text || last.asset?.name || "Attachment").slice(0,180).replace(/\s+/g," ");
  return {count:rows.length + (rows.length === 1 ? " reply" : " replies"),
    preview:who ? who + ": " + text : text};
}

// Everything below the workspace bar is measured in pane pixels, not
// window pixels. Splitting a tab can make a previously wide pane narrow.
export function sideWidth(width, conversation) {
  const min = conversation ? 444 : 324;
  if (!(width >= 470 + min)) return 0;
  return Math.round(Math.min(min+88,Math.max(min,width*0.39)));
}

export function roomThreads(items, topics) {
  const {items:roots,summaries} = groupReplies(items);
  return roots.filter(row=>summaries.has(row.event)).map(row=>{
    const replies = summaries.get(row.event);
    const text = (row.earlier && topics?.[row.event]?.text) || row.text ||
      row.asset?.name || "Attachment";
    return {root:row.event, title:text.slice(0,160).replace(/\s+/g," "),
      time:replies.at(-1).time || 0, ...threadSummary(replies)};
  }).sort((a,b)=>b.time-a.time);
}

export function threadDraftKey(room, root) {
  return root ? JSON.stringify([room,"thread",root]) : room;
}

// History pages overlap in time. Follow the visible edge of this view.
export function pageAnchor(displayed, incoming, step) {
  const common = new Set(incoming.map(row=>row.event));
  const kept = row => row.event && common.has(row.event);
  return (step > 0 ? displayed.find(kept) : displayed.findLast(kept))?.event;
}

export function matchCount(state, data) {
  const {event,hits} = state;
  if (!hits.length) {
    if (data.offline) return "No matches here · Offline";
    if (data.more) return "No matches here";
    return data.newer ? "No matches here · Start of room" : "No matches";
  }
  const index = hits.indexOf(event);
  const count = index < 0 ? hits.length+" here" : (index+1)+" of "+hits.length+" here";
  return !data.more && index===0 ? count+" · Start of room" : count;
}

// Search only text the reader has actually exposed. Large pages can contain
// several MiB. Yield between chunks to stay inside Herdr's QuickJS deadline.
export async function matchingEvents(items, query, pause) {
  const needle = query.trim().toLowerCase();
  const hits = [];
  if (!needle) return hits;
  let size = 0;
  for (const item of items) {
    if (!item.event || item.locked || item.tool || !item.text) continue;
    if (item.text.toLowerCase().includes(needle)) hits.push(item.event);
    size += item.text.length;
    if (size >= 48000) {
      if (!await pause()) return null;
      size = 0;
    }
  }
  return hits;
}

// Paging overlaps up to four batches. Skip old hits, and ignore a new
// arrival at the opposite end while looking for an earlier match.
export function nextPageMatch(before, after, hits, direction) {
  const known = new Set(before.map(item => item.event));
  const matches = new Set(hits);
  let match;
  for (let i = 0; i < after.length; i++) {
    const {event} = after[direction < 0 ? i : after.length - 1 - i];
    if (!event) continue;
    if (known.has(event)) break;
    if (matches.has(event)) match = event;
  }
  return match;
}

// The query lives in this pane only. Older pages use the same authorized
// history reader as scrolling, without passing the search text or a receipt.
export class RoomSearch {
  constructor(host,input) {
    this.host = host;
    this.input = input;
    this.input.on("change", (_,cx) => {
      if (!this.state) return;
      this.state = {key:this.state.key, hits:[], due:Date.now()+120};
      cx.notify();
    });
    this.input.on("submit", (_,cx) => this.move(-1,cx));
  }
  open(cx) {
    const key = this.host.data.key;
    if (!key) return;
    this.state = {key,hits:[]};
    cx.notify();
    cx.timer.after(20, () => {
      if (this.state?.key === key && this.host.here()) this.input.focus();
    });
  }
  close(cx) {
    if (!this.state) return;
    this.state = null;
    this.input.set_value("");
    cx.notify();
  }
  move(direction,cx) {
    const s = this.state, d = this.host.data;
    if (!s || s.key !== d.key || !this.input.value().trim() || s.busy || s.step) return;
    if (s.items !== d.items) { s.due = 0; return; }
    const index = s.hits.indexOf(s.event);
    const next = index < 0 ? (direction < 0 ? s.hits.length-1 : 0) : index+direction;
    if (s.hits[next]) this.jump(s.hits[next],cx);
    else if (!d.offline && (direction < 0 ? d.more : d.newer)) {
      this.host.pageError = "";
      s.step = {direction,left:5};
      cx.notify();
    } else if (s.hits.length) this.jump(direction < 0 ? s.hits.at(-1) : s.hits[0],cx);
  }
  jump(event,cx) {
    const v = this.host.view;
    v.anchor = this.state.event = event;
    v.following = v.armed = v.intent = false;
    this.state.seek = Date.now()+65;
    cx.notify();
  }
  tick(cx) {
    const h = this.host, d = h.data, s = this.state;
    if (!s || s.key !== d.key || !d.items || s.busy || Date.now() < s.due) return;
    if (s.seek && Date.now() >= s.seek) {
      const row = h.view.eventRows?.get(s.event);
      if (row != null) h.view.scroll.scroll_to_item(row);
      s.seek = 0;
      h.settle = Date.now()+200;
      cx.notify();
    }
    if (h.pending || h.sending) return;
    if (h.pageError || d.offline || d.expired || (s.step?.sent && s.items === d.items))
      s.step = null;
    if (s.items !== d.items) {
      const before = s.items, step = s.step;
      s.busy = true;
      cx.spawn(async cx => {
        try {
          const valid = () => this.state === s && h.data.items === d.items;
          const hits = await matchingEvents(d.items,this.input.value(),async () => {
            await cx.sleep(1);
            return valid();
          });
          if (!valid() || !hits) return;
          s.items = d.items;
          s.hits = hits;
          if (!hits.includes(s.event)) s.event = null;
          if (step?.sent) {
            const match = nextPageMatch(before,d.items,hits,step.direction);
            const more = step.direction < 0 ? d.more : d.newer;
            if (match || !more || --step.left === 0) s.step = null;
            else step.sent = false;
            if (match) this.jump(match,cx);
          } else if (!before && hits.length) this.jump(hits.at(-1),cx);
        } finally { s.busy = false; cx.notify(); }
      });
    } else if (s.step && !s.step.sent && h.here()) {
      s.step.sent = true;
      h.paging = -s.step.direction;
      h.load("state","pages="+(d.pages+h.paging)+":",cx);
      cx.notify();
    }
  }
}
