// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// One conversation surface for both Herdr mods. Each adapter supplies plain
// messages, optional controls and a status. No account or terminal access.
import { div, svg } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle, Input, Textarea, TextareaState, Popup, TextView } from "gpui-base";
import { splitEmoji, symbol } from "./emoji.js";


// Native textarea and scoped key handling adapted from:
// werlang/herdr-agent-chat b8fbb67, mods/agent-chat/main.js
// satoramoto-labs/herdr-mods b0f11fb, mods/unified-chat/main.js
/*
MIT License

Copyright (c) 2026 Pablo Werlang

Copyright (c) 2026 Ryan Gavin

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/

// A distinct key context keeps these chords out of terminals and search fields.
export function messageDraft(cx, placeholder) {
  const suggest = "CerebroSuggest > Input";
  cx.bind_keys([
    ...["CerebroCompose > Input", suggest].flatMap(context => [
      {keystroke:"enter", action:"cerebro-send", context},
      ...["ctrl-enter","alt-enter","shift-enter"].map(keystroke =>
        ({keystroke, action:"cerebro-newline", context}))
    ]),
    ...["up", "down", "tab", "escape"].map(keystroke =>
      ({keystroke, action:"suggest-" + keystroke, context:suggest}))
  ]);
  const input = TextareaState.new({placeholder, rows:1});
  input.set_auto_grow(1, 6);
  input.set_soft_wrap(true);
  return input;
}

export const composeHint = "Enter to send  ·  Ctrl, Alt or Shift + Enter for a new line";

function editor(composer, t) {
  const input = composer.input;
  const suggesting = composer.tools?.active(composer);
  const box = v_flex().flex_1().min_w(0).min_h(40).justify_center()
    .key_context(suggesting ? "CerebroSuggest" : "CerebroCompose");
  if (suggesting) {
    for (const key of ["up", "down", "tab", "escape"]) {
      box.on_action("suggest-" + key, (_, cx) => {
        cx.stop_propagation();
        composer.tools.complete(composer, key, cx);
      });
    }
  }
  return box
    .on_action("cerebro-newline", (_, cx) => {
      cx.stop_propagation();
      input.replace("\n");
      cx.notify();
    })
    .on_action("cerebro-send", (e, cx) => {
      cx.stop_propagation();
      if (!suggesting || !composer.tools.complete(composer, "enter", cx)) composer.submit(e, cx);
    })
    .px(12).py(8).rounded(10).border_1().border_color(t.input).bg(t.background)
    .child(Textarea.new(input).w_full().min_w(0).text_size(14).text_color(t.foreground));
}

function clock(time) {
  const d = new Date(time);
  const minute = String(d.getMinutes()).padStart(2, "0");
  return (d.getHours() % 12 || 12) + ":" + minute + (d.getHours() < 12 ? " AM" : " PM");
}

function day(time) {
  const d = new Date(time);
  if (d.toDateString() === new Date().toDateString()) return "Today";
  const months = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
  return months[d.getMonth()] + " " + d.getDate() + ", " + d.getFullYear();
}

export function roomDate(time) {
  if (!time || !Number.isFinite(new Date(time).valueOf())) return "";
  return day(time) === "Today" ? clock(time) : day(time);
}

function stamp(item) {
  if (typeof item.time === "number") return item.time;
  return item.time ? Date.parse(item.time) : NaN;
}

// Port of Cerebro2's model::grouped_with_boundaries and ui::timeline::Run.
// Missing times, tool events and undecryptable messages each stand alone.
function joins(a, b) {
  if (!a || !b || a.mine !== b.mine || a.bot !== b.bot || a.sender !== b.sender ||
      a.thread !== b.thread || a.tool || b.tool || a.locked || b.locked) return false;
  const x = stamp(a), y = stamp(b);
  return y >= x && y - x < 300000 && day(x) === day(y);
}

export function roomMatches(room, query) {
  const link = /^https:\/\/matrix\.to\/#\/([^/?]+)/i.exec(query.trim());
  if (link) {
    try {
      const target = decodeURIComponent(link[1]);
      return target === room.room || (target.startsWith("#") && !!room.aliases?.includes(target));
    } catch (_) { return false; }
  }
  const group = /^group:\d+$/i.test(query.trim());
  if (group) return room.groupme === query.trim().toLowerCase();
  const keys = [room.label,room.peer,room.room,room.inviter,room.groupme,
    room.groupme && "GroupMe",...(room.aliases || []),...(room.search || [])]
    .filter(Boolean).map(value => value.toLowerCase());
  return query.trim().toLowerCase().split(/\s+/).every(word => keys.some(key => key.includes(word)));
}

export function replyPreview(reply, topic) {
  if (!reply?.missingTopic || !topic?.text) return reply;
  return reply.topic ? {...reply, ...topic} : {...reply, subject:topic.text};
}

export function replyHeading(reply) {
  const who = reply.mine ? "You" : reply.display || reply.sender;
  if (reply.topic) return who ? "Thread · " + who : "Thread";
  return who || "Reply";
}

export function matrixLink(room,event) {
  // Escape each fragment component separately, including slashes in old event IDs.
  return "https://matrix.to/#/" + encodeURIComponent(room) + (event ? "/" + encodeURIComponent(event) : "");
}

// Flutter's MessageHoverActions.forSender, with capabilities supplied per row.
// The same relay can post a prompt and a response under one Matrix account.
export function messageActions(item, capabilities = {}) {
  const primary = [], more = [];
  if (!item.locked && !item.tool) {
    if (capabilities.branch) more.push("Branch");
    const copy = item.clipped ? "Copy excerpt" : capabilities.copyImage ? "Copy text" : "Copy";
    if (item.bot) {
      primary.push(capabilities.copyImage ? "Copy image" : copy);
      if (capabilities.copyImage) more.push(copy);
      if (capabilities.silence) primary.push("Silence");
      else if (capabilities.play) primary.push("Play");
      if (capabilities.reply) more.push("Reply");
    } else {
      if (capabilities.react) primary.push("React");
      if (capabilities.reply) primary.push("Reply");
      if (capabilities.copyImage) more.push("Copy image");
      if (item.mine && capabilities.edit) more.push("Edit");
      more.push(copy);
    }
    if (capabilities.thread) more.push("Reply in thread");
  }
  if (item.event && capabilities.room) more.push("Copy link", "Copy room ID");
  if (item.thread && capabilities.room) more.push("Copy thread link");
  if (item.event) more.push("Copy event ID");
  if (item.sender && capabilities.room) more.push("Copy user ID");
  if (more.length) primary.push("More");
  return { primary, more };
}

export function reactionTooltip(entry, toggle) {
  const people = entry.mine ? ["You", ...(entry.others || [])] : (entry.others || []);
  const remaining = entry.count - people.length;
  let names = people.join("\n");
  if (!names) names = entry.count + (entry.count === 1 ? " reaction" : " reactions");
  else if (remaining > 0) names += "\nand " + remaining + " more";
  if (!toggle) return names;
  return names + "\n" + (entry.mine ? "Remove your reaction" : "React · Visible to Matrix servers");
}

const glyphs = { "Copy": "⧉", "Copy image": "⧉", "Copy excerpt": "⧉", Play: "▶", Silence: "■",
  More: "•••", Reply: "↩", React: "☺" };

// Keep the first call as the identity of a live group (Cerebro1). Native
// snapshots contain one thread. Matrix also needs sender, run and time checks.
function followsTool(a, b) {
  if (!a?.tool || !b?.tool || b.boundary || a.sender !== b.sender || a.turn !== b.turn ||
      !!a.event !== !!b.event || a.locked || b.locked ||
      a.reply || b.reply || a.reactions?.length || b.reactions?.length) return false;
  const x = stamp(a), y = stamp(b);
  if (!Number.isFinite(x) || !Number.isFinite(y)) return !a.event;
  return day(x) === day(y) && (!a.event || Math.abs(y - x) < 300000);
}

export function transcriptRows(items, scope) {
  const rows = [];
  for (let index = 0; index < items.length; index++) {
    const item = items[index];
    if (!item.tool) {
      rows.push({item, index});
      continue;
    }
    const key = JSON.stringify([scope, item.event || item.rowId || item.callId || [index,item.time]]);
    let group = rows.at(-1);
    if (!group?.calls || !followsTool(items[index-1], item)) {
      group = {item, index, key, calls:[], failed:0, running:0};
      rows.push(group);
    }
    group.calls.push({item,key});
    if (item.status === "failed") group.failed++;
    if (item.status === "running" || item.status === "pending") group.running++;
  }
  return rows;
}

function chevron(t, open) {
  const direction = open ? "down" : "right";
  return svg("mods/workspace-chrome/chevron-" + direction + ".svg").size(13).text_color(t.dim);
}

export class ToolCards {
  constructor() { this.open = new Set(); }
  toggle(key) {
    if (this.open.delete(key)) return;
    if (this.open.size >= 256) this.open.delete(this.open.values().next().value);
    this.open.add(key);
  }
  action(key) {
    return (_, cx) => { cx.stop_propagation(); this.toggle(key); cx.notify(); };
  }
  call(t, {item, key}, nested) {
    const name = item.title || item.text;
    const body = item.event ? item.text : item.details;
    // A long or multiline title must remain readable in full on demand.
    const details = body && body !== name ? body : name;
    const expandable = !!body || name.includes("\n") || name.length > 48;
    const open = expandable && this.open.has(key);
    const status = item.status || "";
    const color = status === "failed" ? t.blocked : status === "running" ? t.working : t.muted;
    const time = stamp(item);
    return v_flex().min_w(0).flex_none().ml(nested ? 16 : 0)
      .child(h_flex().id("call-" + key).h(30).min_w(0).px(7).gap(7).rounded(6).items_center()
        .accessibility_label(name)
        .when(expandable, el => el.cursor_pointer().hover(s => s.bg(t.hover))
          .on_click(this.action(key)).child(chevron(t, open)))
        .when(!expandable, el => el.child(svg("mods/workspace-chrome/terminal.svg")
          .size(13).text_color(t.dim)))
        .child(div().flex_1().min_w(0).truncate().text_color(t.foreground)
          .child(name.split("\n",1)[0]))
        .when(!!status, el => el.child(div().flex_none().text_size(12).text_color(color).child(status)))
        .when(Number.isFinite(time), el => el.child(div().flex_none().text_size(11)
          .text_color(t.dim).child(clock(time)))))
      .when(open, el => el.child(div().min_w(0).ml(24).px(10).py(8).rounded(7)
        .font_family("monospace").text_size(12).bg(t.raised).text_color(t.foreground)
        .child(details)));
  }
  render(t, group) {
    const {key, calls, failed, running} = group;
    const panel = v_flex().pt(6).flex_none().min_w(0).text_size(13);
    if (calls.length === 1) return panel.child(this.call(t, calls[0], false));
    const id = "group-" + key;
    const open = this.open.has(id);
    const label = calls.length + " tool calls";
    return panel.child(h_flex().id(id).h(32).px(8).gap(8).rounded(7).items_center()
      .accessibility_label((open ? "Collapse " : "Expand ") + label)
      .cursor_pointer().hover(s => s.bg(t.hover)).on_click(this.action(id))
      .child(svg("mods/workspace-chrome/terminal.svg").size(15).text_color(t.muted))
      .child(div().font_medium().text_color(t.muted).child(label))
      .when(failed > 0, el => el.child(div().text_color(t.blocked).child(failed + " failed")))
      .when(running > 0, el => el.child(div().text_color(t.working).child(running + " in progress")))
      .child(chevron(t, open)))
      .when(open, el => el.children(calls.map(call => this.call(t, call, true))));
  }
}

// Use Herdr's native CommonMark renderer for formatted messages. Plain
// chat retains its original line breaks, indentation and bubble width.
export function isRich(text) {
  // Only the first possible opener per line needs a closing delimiter.
  // Re-scanning the suffix after every underscore or bracket stalls QuickJS.
  if (text.includes("_")) {
    for (const line of text.split("\n")) {
      const start = /(?:^|\s)_{1,2}\S/.exec(line);
      if (start && /_(?=\s|$|[.,!?])/.test(line.slice(start.index + start[0].length)))
        return true;
    }
  }
  return /(?:^|\n) {0,3}(?:#{1,6}\s|> |(?:[-+*]|\d+[.)])\s|\x60{3}|~{3}|[-=*]{3,}[ \t]*$)|\x60[^\n\x60]+\x60|\*[^*\s][^*\n]*\*|\*\*[^*\n]+\*\*|~~[^~\n]+~~|\[[^\[\]\n]*\](?:\(|\[)|https?:\/\/|^[ \t]*\|.+\|[ \t]*$/m.test(text);
}

export function markdownSource(text) {
  // Never turn a message into an image fetch. Leave code samples intact.
  let fence;
  return text.split(/\r\n?|\n/).map((line, index, lines) => {
    const delimiter = /^ {0,3}(\x60{3,}|~{3,})(.*)$/.exec(line);
    if (fence) {
      if (delimiter && delimiter[1].startsWith(fence) && !delimiter[2].trim()) fence = null;
      return line;
    }
    if (delimiter) { fence = delimiter[1]; return line; }
    const safe = line.replace(/!\[/g, (token, index) => {
      let pos=index;
      while (pos>0 && line[pos-1]==="\\") pos--;
      return (index-pos)%2 ? token : "\\"+token;
    });
    // CommonMark reflows a single newline. Mark it as a hard break only in
    // the display copy, keeping blank lines, code and explicit breaks intact.
    if (!line.trim() || !lines[index + 1]?.trim() || /^(?: {4}|\t)| {2}$/.test(line) ||
        /(?:^|[^\\])(?:\\\\)*\\$/.test(line)) return safe;
    return safe + "  ";
  }).join("\n");
}

// Offsets must refer to the display copy, after Markdown line breaks.
// Only match handles and complete IDs named by the event's m.mentions.
export function mentionRanges(source, ids) {
  if (!ids?.length || !source.includes("@")) return [];
  const names = new Set();
  for (const id of ids) {
    names.add(id.toLowerCase());
    names.add(id.split(":", 1)[0].toLowerCase());
  }
  const ranges = [];
  let code = 0;
  const token = /\x60+|(?:^|[\s([{>*~"'])@[\w=+./-]+(?::(?:\[[\da-f:]+\]|[\w.-]+)(?::\d+)?)?/gi;
  let match;
  while (ranges.length < 32 && (match = token.exec(source))) {
    if (match[0][0] === "\x60") {
      if (!code || code === match[0].length) code = code ? 0 : match[0].length;
      continue;
    }
    if (code) continue;
    const start = match.index + match[0].indexOf("@");
    let end = token.lastIndex;
    while (source[end-1] === ".") end--;
    const name = source.slice(start, end);
    if (names.has(name.toLowerCase())) ranges.push([start, start + name.length]);
  }
  return ranges;
}

// Herdr labels can't be selected. Escape plain text for the selectable
// Markdown view. Its HTML view would collapse consecutive spaces.
export function literalText(text) {
  return text.replace(/[\\\x60*_{}\[\]()<>#&!~|=+$\-.]/g,"\\$&")
    .replace(/\t/g,"&#9;").replace(/^ /gm,"&#32;").replace(/\r\n?|\n/g,"  \n");
}

function prose(id, text, color, rich = isRich(text), mentions, highlight) {
  const formatted = rich || (mentions?.length && text.includes("@")) ? markdownSource(text) : text;
  const ranges = mentionRanges(formatted, mentions);
  const source = rich || ranges.length ? formatted : literalText(text);
  const view = TextView.markdown(id, source).selectable(true).scrollable(false)
    .raw_html(false).font_family("Noto Sans").text_color(color)
    .on_link_click((url,cx) => {
      if (/^https?:\/\/[^/\s?#]+(?:[/?#]|$)/i.test(url)) cx.open_url(url);
    });
  for (const [start, end] of ranges) view.highlight_range(start, end, highlight);
  return view;
}

function paragraph(id, text, color, rich = isRich(text), mentions, highlight) {
  const runs = splitEmoji(text);
  // Keep mixed text and emoji together so one selection spans the whole line.
  // Only short emoji-only lines use the large local glyphs.
  if (!runs || runs.some(r => !r.glyph && r.text.trim()) || runs.filter(r => r.glyph).length>8)
    return prose(id,text,color,rich,mentions,highlight);
  return h_flex().min_w(0).items_center().flex_wrap().children(runs.map(r =>
    r.glyph ? symbol(r.glyph,28) : div().w(5).flex_none()));
}

// Keep compound Markdown in the native parser. An ordinary line with
// emoji can be rendered separately from adjacent headings or code fences.
export function messageBlocks(text, rich = isRich(text)) {
  if (!text.includes("\n")) return [{text, inline:true}];
  if (text.length > 6000 || text.split("\n", 33).length > 32 || !splitEmoji(text)) return [{text}];
  const blocks = [], pending = [];
  function flush() {
    const part = pending.join("\n").replace(/^\n+|\n+$/g,"");
    if (part) blocks.push({text:part});
    pending.length = 0;
  }
  let fence;
  for (const line of text.split("\n")) {
    const marker = /^ {0,3}(\x60{3,}|~{3,})(.*)$/.exec(line);
    if (fence) {
      if (marker && marker[1].startsWith(fence) && !marker[2].trim()) fence = null;
      pending.push(line);
      continue;
    }
    if (marker) fence = marker[1];
    if (rich && (fence || /^(?:\s|>|#|[*+-]\s|\d+[.)]\s)|\|/.test(line) || !splitEmoji(line))) {
      pending.push(line);
    } else {
      flush();
      blocks.push({text:line, inline:true});
    }
  }
  flush();
  return blocks;
}

// Match each top-level fence with a closing run of the same character
// at least as long. Keep the source bytes between them for the clipboard.
export function chatBlocks(text, rich = isRich(text)) {
  if (!/^(?: {0,3})(?:\x60{3,}|~{3,})/m.test(text)) return messageBlocks(text, rich);
  const blocks=[];
  let start=0, opening=null;
  function proseUntil(end) {
    const part=text.slice(start,end).replace(/^(?:\r?\n)+|(?:\r?\n)+$/g,"");
    if (part) blocks.push(...messageBlocks(part));
  }
  for (const line of text.matchAll(/^ {0,3}(\x60{3,}|~{3,})([^\r\n]*)(?:\r?\n|$)/gm)) {
    const [,marker,info]=line;
    if (!opening) {
      if (marker[0]==="\x60" && info.includes("\x60")) continue;
      proseUntil(line.index);
      opening={marker,index:line.index,body:line.index+line[0].length};
    } else if (marker.startsWith(opening.marker) && !info.trim()) {
      start=line.index+line[0].length;
      blocks.push({text:text.slice(opening.index,start),code:text.slice(opening.body,line.index)});
      opening=null;
    }
  }
  if (opening) blocks.push({text:text.slice(opening.index),code:text.slice(opening.body)});
  else proseUntil(text.length);
  return blocks;
}

function rgb(value) {
  return /^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(value) ? parseInt(value.slice(1,7),16) : null;
}

function luminance(color) {
  const linear=shift=>{
    const v=((color>>shift)&255)/255;
    return v<=0.04045 ? v/12.92 : ((v+0.055)/1.055)**2.4;
  };
  return 0.2126*linear(16)+0.7152*linear(8)+0.0722*linear(0);
}

// Keep the theme's text color. Reduce the tint if it would drop normal
// text below 4.5:1 contrast against the outgoing bubble.
export function bubbleColors(t, mine) {
  const ink=t.foreground, bg=rgb(t.background), accent=rgb(t.accent), fg=rgb(ink);
  const highlight=accent===null ? t.selected : t.accent.slice(0,7)+(mine?"99":"59");
  if (!mine) return {fill:t.raised,ink,highlight};
  if (bg===null || accent===null || fg===null) return {fill:t.selected,ink,highlight};
  const text=luminance(fg)+0.05;
  for (const tint of [0.30,0.20,0.10]) {
    const channel=shift=>Math.round(((bg>>shift)&255)*(1-tint) + ((accent>>shift)&255)*tint);
    const color=(channel(16)<<16) | (channel(8)<<8) | channel(0);
    const surface=luminance(color)+0.05;
    if (Math.max(text/surface,surface/text)>=4.5)
      return {fill:"#"+color.toString(16).padStart(6,"0"),ink,highlight};
  }
  return {fill:t.background,ink,highlight};
}

function messageBody(id, item, color, view, highlight, width) {
  const text = item.text;
  const rich = !item.locked && isRich(text);
  let body = v_flex().text_size(15).gap(rich ? 7 : 2);
  if (item.locked) return body.opacity(0.7).child(text);
  // Herdr parses large Markdown asynchronously on each remount. Reserve the
  // measured text height so a brief empty frame cannot clamp the scroll offset.
  // Use a lower threshold than the parser's 4 KiB to include non-ASCII
  // characters and formatting added to the display copy.
  if (view.virtual && text.length >= 1024) {
    const box = view.textBox(id, text, width);
    body = body.id(id+"-size").min_h(box.height).on_size_change((size,cx) => {
      const height = size.height / box.zoom;
      if (height > box.height) {
        box.height = height;
        // Include the reservation in the cached snapshot even in a quiet room.
        cx.notify();
      }
    });
  }
  return body.children(chatBlocks(text, rich).map((block, i) => {
    if (!block.text) return div().h(20);
    if (block.code!==undefined) {
      const key=id+"-code-"+i;
      return v_flex().min_w(0).gap(4)
        .child(h_flex().justify_end().child(h_flex().id(key).h(24).px(8).rounded(6)
          .cursor_pointer().items_center().hover(s=>s.opacity(0.7))
          .accessibility_label("Copy code").tooltip("Copy code")
          .on_click((_,cx)=>{
            cx.stop_propagation();
            cx.write_to_clipboard(block.code);
            view.copiedCode=key;
            cx.notify();
            cx.timer.after(1100,cx=>{
              if (view.copiedCode===key) { view.copiedCode=null; cx.notify(); }
            });
          }).text_size(12).font_medium().child(view.copiedCode===key ? "Copied" : "Copy code")))
        .child(prose(key+"-body",block.text,color,true));
    }
    const render = block.inline ? paragraph : prose;
    return render(id+"-"+i,block.text,color,block.text === text ? rich : undefined,
      item.mentions, highlight);
  }));
}

// Herdr's virtual list only accepts inert rows. Keep real buttons and editors
// in a bounded window. The spacers retain measured heights when scrolling back.
export function windowStart(heights, offset, height, limit) {
  const last = Math.max(0,heights.length-limit);
  if (!last || offset <= 0) return 0;
  let y=0, i=0;
  while (i<heights.length && y+heights[i]<=offset+height/2) y+=heights[i++];
  return Math.min(last,Math.max(0,i-Math.floor(limit/2)));
}

const ROWS = 20;

export class Conversation {
  constructor(virtual = false) {
    this.virtual = virtual;
    this.heights = new Map();
    this.boxes = new Map();
    this.start = 0;
    this.scroll = ScrollHandle.new();
    this.tools = new ToolCards();
    this.last = 0;
  }
  track(cx) {
    if (!this.virtual || !this.entries || this.entries.length<=ROWS) return;
    const s=this.scroll, height=s.viewport_size().height;
    if (!height) return;
    const last=this.entries.length-ROWS;
    const offset=s.offset().y;
    const next=this.following || offset+height>=s.content_size().height-2 ? last :
      windowStart(this.entries.map(e=>this.height(e)),offset,height,ROWS);
    if (this.start!==next && (next===0 || next===last || Math.abs(next-this.start)>=3)) {
      this.start=next;
      this.hovered=null; this.expanded=null;
      cx.notify();
    }
  }
  textBox(id, text, width) {
    let box = this.boxes.get(id);
    if (!box || box.text !== text || box.width !== width || box.zoom !== this.zoom) {
      box = {text, width, zoom:this.zoom, height:0};
    }
    this.visibleBoxes.set(id, box);
    return box;
  }
  height(entry) {
    return this.heights.get(entry.item.event || entry.item.rowId) || (entry.item.reply ? 136 : 88);
  }
  // Keep the reader's position if they have scrolled away from the tail.
  scrolled() {
    this.following = false;
    this.intent = true;
    this.armed = true;
  }
  atTop(fill = true) {
    const s = this.scroll, height = s.viewport_size().height;
    if (!height) return false;
    if (s.content_size().height <= height + 1) return fill;
    if (s.offset().y > 12) {
      this.armed = true;
      return false;
    }
    if (!this.armed) return false;
    this.armed = false;
    return true;
  }
  pageStep(data, fill = true) {
    // The wheel can reach an edge before the first timer tick or during
    // another request. Retain that intent until the room is ready to page.
    // Fill a short viewport, but never discard the newest page just
    // because a room contains mostly invisible state events.
    if (data.more && this.atTop((fill && !data.full) || this.intent)) {
      this.intent = false;
      return 1;
    }
    if (data.newer && this.intent && this.scroll.viewport_size().height && !this.away()) {
      this.intent = false;
      return -1;
    }
    return 0;
  }
  away() {
    const s = this.scroll;
    return s.content_size().height - s.viewport_size().height - s.offset().y > 24;
  }
  arriving(previous, next) {
    if (!next?.length || !previous?.length) {
      this.waiting = false;
      return !!next?.length;
    }
    const a = previous.at(-1), b = next.at(-1);
    // A reaction, edit or status change on the tail is not a new message.
    if (a?.event && a.event === b?.event) return false;
    if (a?.callId && a.callId === b?.callId) return false;
    if (JSON.stringify(a) === JSON.stringify(b)) return false;
    this.waiting = this.away();
    return !this.waiting;
  }
  scrollToEnd() {
    this.following = true;
    this.intent = false;
    this.waiting = false;
    if (this.virtual) this.start=Math.max(0,(this.entries?.length||0)-ROWS);
    this.scroll.scroll_to_item(this.last);
  }
  button(id, label, fn, t, primary = false) {
    return h_flex().id(id).h(34).px(13).rounded(8).items_center().flex_none()
      .bg(primary ? t.solid : t.raised).text_color(primary ? t.solid_foreground : t.foreground)
      .text_size(13).cursor_pointer().hover(s => s.opacity(0.8)).on_click(fn).child(label);
  }
  box(input, t) {
    return Input.new(input).h(40).px(13).rounded(10).border_1().border_color(t.input)
      .bg(t.background).text_size(14).text_color(t.foreground);
  }
  toolbar(t, item, index, capabilities) {
    const { primary, more } = messageActions(item, capabilities);
    const expanded = this.expanded === item;
    const activate = (label, cx) => {
      cx.stop_propagation();
      this.expanded = null;
      if (label === "More") {
        this.expanded = item;
      } else if (label === "Copy image") {
        capabilities.copyImage(cx);
      } else if (label.startsWith("Copy")) {
        const value = label === "Copy link" ? matrixLink(capabilities.room,item.event)
          : label === "Copy thread link" ? matrixLink(capabilities.room,item.thread)
          : label === "Copy room ID" ? capabilities.room : label === "Copy user ID" ? item.sender
          : label === "Copy event ID" ? item.event : item.text;
        cx.write_to_clipboard(value);
        this.copied = item;
        cx.timer.after(1100, cx => {
          if (this.copied === item) { this.copied = null; cx.notify(); }
        });
      } else {
        const key = label === "Reply in thread" ? "thread" : label.toLowerCase();
        capabilities[key](item, cx);
      }
      cx.notify();
    };
    // Reserve the strip even when hidden. Only mount visible click targets.
    const slot = h_flex().w(100).flex_none().px(4).items_center()
      .when(item.mine, el => el.justify_end());
    if ((this.hovered !== index && !capabilities?.open) || !primary.length) return slot;
    if (this.copied === item) return slot.child(div().text_size(12).text_color(t.muted).child("Copied"));
    if (expanded) {
      return slot.child(v_flex().w(100).rounded(8).bg(t.raised)
        .children(more.map(label => h_flex().id("menu-" + index + label).h(26).px(6)
          .items_center().cursor_pointer().rounded(7).hover(el => el.bg(t.hover))
          .when(label === "Branch", el => el.tooltip("Branch through this message in a new tab"))
          .text_size(12).child(label).on_click((_, cx) => activate(label, cx)))));
    }
    return slot.children(primary.map(label => {
      const button = h_flex().id("action-" + index + label)
        .w(30).h(30).rounded(15).items_center().justify_center().cursor_pointer()
        .tooltip(label === "Play" ? capabilities.playHint || label :
          label === "Silence" ? "Stop reading aloud" : label).accessibility_label(label).text_color(t.muted)
        .hover(el => el.bg(t.hover).text_color(t.foreground))
        .text_size(label === "More" ? 12 : 17).child(glyphs[label])
        .on_click((_, cx) => activate(label, cx));
      if (label !== "React") return button;
      return Popup.new("react-" + item.event, button).w(30).h(30)
        .anchor(item.mine ? "bottom_right" : "bottom_left")
        .when(!!capabilities.open, popup => popup.content(this.reactions(t, item, capabilities)));
    }));
  }
  reactions(t, item, controls) {
    const dismiss = (_, cx) => controls.close(cx);
    return h_flex().id("reaction-picker").track_focus(controls.focus)
      .on_key_down((e,cx) => {
        if (e.key === "escape") { cx.stop_propagation(); controls.close(cx,true); }
      })
      .on_mouse_down_out(dismiss)
      .on_mouse_down("left", (_,cx) => cx.stop_propagation())
      .px(5).py(5).rounded(23).shadow_md().bg(t.background).border_1().border_color(t.border)
      .items_center().gap(2)
      .children(controls.emoji.map((emoji,i) => {
        const active = item.reactions?.some(r => r.mine && r.key === emoji);
        return h_flex().id("pick-" + i).size(35).rounded(18).items_center().justify_center()
          .cursor_pointer().accessibility_label(emoji)
          .when(active, el => el.bg(t.selected).border_1().border_color(t.accent))
          .tooltip(active ? "Remove your reaction" : "React · Visible to Matrix servers")
          .hover(el => el.bg(t.hover))
          .on_click((_,cx) => {
            cx.stop_propagation();
            controls.close(cx,true);
            controls.toggle(item, emoji, cx);
          }).child(symbol(emoji,23));
      }));
  }
  width() {
    const pane = this.paneWidth || this.scroll.viewport_size().width || 760;
    return Math.max(100, Math.floor(Math.min(pane - 166, pane * 0.82)));
  }
  bubble(t, item, top, bottom, showSenders, index, capabilities, scope) {
    const mine = item.mine;
    const time = stamp(item);
    const label = showSenders && !mine && !top ? item.display || item.sender : "";
    const portrait = showSenders && !mine && capabilities?.avatar;
    const profile = (el, part) => !capabilities?.member ? el :
      el.id("member-" + part + "-" + index).cursor_pointer()
        .accessibility_label("View " + label + " · " + item.sender)
        .hover(s => s.opacity(0.78)).on_click((_,cx) => {
          cx.stop_propagation();
          capabilities.member(cx);
        });
    const width = Math.max(100, this.width() - (portrait ? 40 : 0));
    const audio = capabilities?.attachment && item.asset?.kind === "audio";
    const {fill,ink,highlight}=bubbleColors(t,mine);
    const caption = !capabilities?.attachment || (item.asset?.kind==="animation"
      ? !!item.text && item.text!==item.asset.name
      : (!audio && item.asset?.kind !== "file") || item.asset.name !== item.text);
    const stampText = Number.isFinite(time) ? (item.edit ? "edited · " : "") + clock(time) : "";
    const footerTime = !audio || caption ? stampText : "";
    const readers = capabilities?.readers;
    const reply = capabilities?.inThread && item.thread
      ? (item.reply?.topic && !item.reply.explicit ? null : item.reply)
      : replyPreview(item.reply, capabilities?.topic);
    const bubble = v_flex().max_w(width).min_w(0).rounded(audio ? 22 : 18).px(16).py(10).gap(4)
      .when(top, el => mine ? el.rounded_tr(5) : el.rounded_tl(5))
      .when(bottom, el => mine ? el.rounded_br(5) : el.rounded_bl(5))
      .bg(fill).text_color(ink)
      .when(!!label, el => el.child(profile(div(),"name").text_size(12).font_semibold()
        .when(!!item.display, el => el.tooltip(item.sender)).child(label)))
      .when(!!reply, el => el.child(v_flex().border_l_2()
        .border_color(t.muted).px(9).gap(2).opacity(0.85)
        .when(!!reply.subject && !capabilities?.inThread, box => box.child(div().text_size(12).truncate()
          .child("Thread · " + reply.subject)))
        .child(div().text_size(12).font_semibold().child(replyHeading(reply)))
        .child(div().text_size(13).truncate().child(reply.text))))
      .when(!!capabilities?.attachment, el => el.child(capabilities.attachment(width, {
        mine, ink, timestamp: !caption && audio ? stampText : ""
      })))
      .when(!!capabilities?.transcript, el => el.child(capabilities.transcript()))
      .when(caption && !capabilities?.transcript, el =>
        el.child(messageBody(JSON.stringify(["body",scope,item.event || item.rowId || index,item.edit]),
          item,ink,this,highlight,width)))
      .when(!!footerTime || !!readers,el=>el.child(h_flex().justify_end().items_center().gap(6)
        .when(readers!==undefined,line=>line.min_h(18))
        .when(!!footerTime,line=>line.child(div().text_size(11).opacity(0.7).child(footerTime)))
        .when(!!readers,line=>line.child(readers))));
    let body = bubble;
    if (item.reactions?.length) {
      body = v_flex().max_w(width).min_w(0)
        .when(mine, el => el.items_end()).when(!mine, el => el.items_start())
        .child(bubble.pb(16));
      body.child(h_flex().mt(-9).mx(10).gap(3).flex_wrap()
        .when(!mine, el => el.self_end()).when(mine, el => el.self_start()).children(item.reactions.map((entry,i) => {
        const toggle = capabilities?.toggle && capabilities?.emoji?.includes(entry.key);
        const tip = reactionTooltip(entry,toggle);
        return h_flex().id("emoji-" + index + "-" + i).rounded(12).px(7).py(3).gap(4)
          .items_center().text_size(13).bg(t.background).text_color(t.foreground)
          .border_1().border_color(entry.mine ? t.accent : t.input)
          .tooltip(tip).accessibility_label(entry.key + " " + tip.split("\n").join(", "))
          .when(!!toggle, el => el.cursor_pointer().hover(s => s.bg(t.hover))
            .on_click((_,cx) => { cx.stop_propagation(); capabilities.toggle(item,entry.key,cx); }))
          .child(symbol(entry.key,17)).child(String(entry.count));
      })));
    }
    const tools = this.toolbar(t, item, index, capabilities);
    return h_flex().id("message-" + index).w_full().flex_none().items_center().pt(top ? 2 : 8)
      .on_hover((over, cx) => {
        if (!over && this.hovered !== index) return;
        this.hovered = over ? index : null;
        this.expanded = null;
        cx.notify();
      })
      .when(!!portrait, el => el.child(div().w(40).flex_none().self_start()
        .when(!!label, slot => profile(slot,"photo").child(portrait(label)))))
      .when(mine, el => el.justify_end()).children(mine ? [tools, body] : [body, tools]);
  }
  history(t, { items, showSenders, empty, capabilities, scope, zoom, threads, found, findBar }) {
    const rows = [];
    this.eventRows = new Map();
    this.zoom = zoom || 1;
    this.visibleBoxes = new Map();
    if (this.scope !== scope || this.heights.size>800) {
      this.scope=scope;
      this.heights.clear();
    }
    const entries = this.entries = transcriptRows(items, scope);
    const max = this.virtual ? Math.max(0, entries.length-ROWS) : 0;
    if (this.anchor) {
      const i=entries.findIndex(e => (e.item.event || e.item.rowId)===this.anchor ||
        e.calls?.some(call=>call.item.rowId===this.anchor));
      this.start=Math.max(0, i-5);
      this.anchor=null;
      this.following=false;
    }
    const start=this.start=this.following!==false ? max : Math.min(this.start,max);
    const end=max ? Math.min(entries.length,start+ROWS) : entries.length;
    const spacer = list => div().flex_none().h(list.reduce((h,e)=>h+this.height(e),0));
    if (start) rows.push(spacer(entries.slice(0,start)));
    let date = start ? day(stamp(entries[start-1].item)) : "";
    for (let k=start; k<end; k++) {
      const entry=entries[k], {item,index:i}=entry;
      const time=stamp(item), next=Number.isFinite(time) ? day(time) : "";
      const id=item.event || item.rowId;
      if (id) this.eventRows.set(id,rows.length);
      if (entry.calls && item.rowId) {
        for (const call of entry.calls) this.eventRows.set(call.item.rowId,rows.length);
      }
      const summary=threads?.summaries?.get(id);
      const body=threads && item.earlier ? div().pt(10).text_size(14).font_semibold()
        .truncate().child(threads.topics?.[id]?.text || item.text) :
        entry.calls ? this.tools.render(t,entry) :
        this.bubble(t,item,k>start && !threads?.summaries?.has(items[i-1]?.event) &&
          joins(items[i-1],item),!summary && joins(item,items[i+1]),
          showSenders,i,capabilities?.(item),scope);
      if (this.virtual) {
        rows.push(v_flex().id("row-"+(id || i)).w_full().flex_none()
          .when(!!found && id===found, el=>el.bg(t.hover).rounded(8).border_1().border_color(t.solid))
          .on_size_change(size=>{
            if (size.height>0 && id) this.heights.set(id,size.height/(zoom || 1));
          })
          .when(!!next && next!==date,el=>el.child(h_flex().justify_center().py(8)
            .text_color(t.dim).text_size(12).font_semibold().child(next)))
          .child(body)
          .when(!!summary,el=>el.child(threads.preview(item,summary,i))));
      } else {
        if (next && next!==date) rows.push(h_flex().justify_center().flex_none().py(8)
          .text_color(t.dim).text_size(12).font_semibold().child(next));
        rows.push(body);
      }
      if (next) date=next;
    }
    // Keep text measurements only for the current window of visible rows.
    this.boxes = this.visibleBoxes;
    if (end<entries.length) rows.push(spacer(entries.slice(end)));
    this.last = Math.max(0, rows.length - 1);
    const pauseFollow = () => this.scrolled();
    return v_flex().id("messages").flex_1().min_h(0).px(28).py(14)
      .on_scroll_wheel(pauseFollow).on_mouse_down("left",pauseFollow)
      .on_size_change((size,cx) => {
        if (size.width > 0 && (this.paneWidth !== size.width || this.paneHeight !== size.height)) {
          const tail = this.following || !this.away();
          this.paneWidth = size.width; this.paneHeight = size.height; cx.notify();
          if (tail && !this.waiting && !findBar) cx.timer.after(60, cx => {
            if (!this.waiting && (this.following || !this.away())) { this.scrollToEnd(); cx.notify(); }
          });
        }
      })
      .overflow_y_scrollbar().mode("hover").track_scroll(this.scroll)
      .children(rows).when(!rows.length, el => el.child(div().text_color(t.muted)
        .child(empty || "No recent messages.")));
  }
  footer(t, data) {
    const { composer, status, accessory } = data;
    const tools=composer?.tools;
    const extra=tools?.extra(composer,t);
    const suggestions=tools?.suggestions(composer,t);
    return v_flex().w_full().flex_none().bg(t.background).text_color(t.foreground).border_t_1()
      .border_color(t.input).px(14).py(9).gap(6)
      .when(!!composer?.resize,el=>el.on_size_change(composer.resize))
      .when(!!extra,el=>el.child(extra))
      .when(!!accessory, el => el.child(accessory))
      .when(!!suggestions, el => el.child(suggestions))
      .when(!!composer, el => el.child(h_flex().items_center().gap(6)
        .when(!!tools && !composer.saving && composer.upload,el=>el.child(tools.attach(composer,t)))
        .child(editor(composer, t))
        .when(!!tools,el=>el.child(tools.right(composer,t)))
        .child(this.button("send", composer.saving ? (composer.sending ? "Saving…" : "Save") :
          composer.sending ? "Sending…" : "Send",
          composer.submit, t, true))))
      .child(div().text_size(12).text_color(t.muted).child(status));
  }
  render(t, data) {
    const { title, subtitle, actions, body, composer, status } = data;
    const header = !data.inline && h_flex().items_center().flex_none().px(20).py(14).gap(10)
      .border_b_1().border_color(t.input)
      .child(data.avatar || h_flex().w(38).h(38).rounded(19).justify_center().items_center()
        .bg(t.solid).text_color(t.solid_foreground).text_size(17).font_semibold()
        .child(Array.from(title)[0]))
      .child(v_flex().flex_1().min_w(0).gap(4)
        .child(div().text_size(17).font_semibold().truncate().child(title))
        .child(div().text_color(t.muted).text_size(12).truncate().child(subtitle)))
      .children(actions);
    return v_flex().size_full().min_h(0).bg(t.background).text_color(t.foreground)
      .text_size(14).when(!data.inline, el => el.child(header))
      .when(!!data.callView, el => el.child(data.callView))
      .when(!!data.findBar, el => el.child(data.findBar))
      .child(body || this.history(t, data))
      .when(!!data.latest || (this.waiting && !!data.items?.length), el => el.child(h_flex().justify_center()
          .child(this.button("latest", data.latest ? "Latest  ↓" : "New messages  ↓", (_, cx) => {
            if (data.latest) return data.latest(cx);
            this.scrollToEnd(); cx.notify();
          }, t))))
      .when(!!status || !!composer, root => root.child(this.footer(t, data)));
  }
}
