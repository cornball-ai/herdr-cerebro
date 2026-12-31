// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div, image, svg } from "gpui-kit";
import { v_flex, h_flex, Popup, Input, InputState } from "gpui-base";
import { pickFiles, writeTextFile, window } from "herdr";
import { imageClipboard } from "./desktop.js";
import { shortcodeAt, searchEmoji, insertEmoji } from "./shortcodes.js";
import { symbol } from "./emoji.js";

const pages = [
  ["Faces","😀 😃 😄 😁 😆 😅 😂 🤣 😊 😇 🙂 🙃 😉 😌 😍 🥰 😘 😋 😜 🤪 🤨 🧐 🤓 😎 🥳 😏 😒 😔 😟 😕 🙁 😣 😢 😭 😤 😠 🤬 🤯 😳 🥺 😱 😬 🫣 🤔 🤫 🫡 😴 🤗"],
  ["Hands","👍 👎 👏 🙌 🤝 💪 ✌️ 🤞 👌 🤌 🫶 🤟 🤘 🤙 👋 🖐️ ✋ 🫰 👊 ✊ 🤛 🤜 🙏 ✍️ 👀 👂 👣 🧠 👶 👧 👦 🧑 👩 👨 🧔 👵 👴 🤦 🤷 🙋 🧑‍💻 🧑‍🎨 👑 🥇 🏆 💃 🕺 🏃"],
  ["Hearts","❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❤️‍🩹 ❤️‍🔥 💕 💞 💓 💗 💖 💘 💝 💟 ❣️ 💋 🌹 🌻 🌈 🌟 ✨ ⭐ 💫 💥 🔥 🎉 🎊 🎁 🎂 🎈 🎶 💯 ✅ ❌ ⚠️ 🚀 ☀️ 🌙 🌎 ⚡ 💡 👏"],
  ["More","🐶 🐱 🦊 🐻 🐼 🐨 🦁 🐮 🐷 🐸 🐵 🐥 🦆 🦉 🦄 🐝 🦋 🐢 🐙 🐬 🌲 🌴 🌱 🍀 🍎 🍌 🍉 🍒 🥑 🌽 🌮 🍕 🍔 🍟 🍣 🍿 🍩 🍪 🍫 🧁 ☕ 🍻 🥂 🍷 ⚽ 🏀 ⚾ 🎸"],
];

function icon(id, name, label, t, click, active=false) {
  return h_flex().id(id).size(32).flex_none().items_center().justify_center()
    .rounded(16).cursor_pointer().tooltip(label).accessibility_label(label)
    .text_color(active ? t.accent : t.muted)
    .hover(b => b.bg(t.hover).text_color(t.foreground))
    .when(active,b => b.bg(t.selected))
    .on_click((_,cx)=>{cx.stop_propagation();click(cx);})
    .child(svg("mods/cerebro-views/"+name+".svg").size(21));
}

// The picker and microphone belong to the original draft. Async results never
// move with focus to a different conversation, and neither action sends.
export class Composer {
  constructor(cx,helper,current) {
    this.helper=helper;
    this.current=current;
    this.search = InputState.new({placeholder:"Search emoji or :shortcode:"});
    cx.bind_keys([{keystroke:"escape", action:"emoji-close", context:"CerebroEmojiPicker > Input"}]);
    this.results = [];
    this.start = 0;
    this.search.on("change", (_, cx) => {
      this.start = 0;
      this.results = searchEmoji(this.search.value());
      cx.notify();
    });
    this.search.on("submit", (_, cx) => {
      const c = this.pickingFor;
      if (c) this.choose(c, this.results[this.start]?.glyph, cx);
    });
    this.files=new Map();
    this.pastes = new WeakMap();
    this.page=0;
    this.problem="";
    cx.timer.every(950,cx=>this.pulse(cx));
  }
  file(key) { return this.files.get(key); }
  get busy() { return !!(this.take || this.picking); }
  discard(paste, cx) {
    if (!paste?.id) return;
    cx.spawn(async () => {
      try { await this.helper(["--discard-paste", paste.id]); } catch {}
    });
  }
  clear(key, file, cx) {
    if (!file || this.files.get(key) !== file) return;
    this.files.delete(key);
    this.discard(this.pastes.get(file), cx);
  }
  paste(c, cx) {
    if (!c?.key || this.busy || c.sending || !this.current(c.key)) return;
    if (c.upload && !imageClipboard()) {
      this.problem = "Use + to attach an image from a file on this desktop.";
      cx.notify();
      return;
    }
    if (!c.upload || this.file(c.key)) {
      this.problem = !c.upload ? "Image attachments aren’t available here." :
        "Remove the current file before pasting another image.";
      cx.notify();
      return;
    }
    this.problem = "";
    this.picking = true;
    this.resetEmoji();
    cx.spawn(async cx => {
      try {
        const paste = await this.helper(["--paste-image"], 18000);
        if (!this.current(c.key) || this.file(c.key)) {
          this.discard(paste, cx);
          return;
        }
        this.files.set(c.key, paste.file);
        this.pastes.set(paste.file, paste);
        c.input.focus();
      } catch (e) {
        if (this.current(c.key)) this.problem = e.message || "Could not paste this image.";
      } finally {
        this.picking = false;
        cx.notify();
      }
    });
    cx.notify();
  }
  pick(c,cx) {
    if (this.busy || c.sending) return;
    this.problem=""; this.picking=true; this.open=null;
    cx.spawn(async cx=>{
      try {
        const paths=await pickFiles({prompt:"Attach",multiple:false});
        if (!paths?.length || !this.current(c.key)) return;
        const file=await this.helper(["--ticket"]);
        await writeTextFile(file.dir+"/"+file.id+".draft",JSON.stringify({path:paths[0]}),null);
        const item=await this.helper(["--file",file.id]);
        if (this.current(c.key)) {
          this.clear(c.key, this.file(c.key), cx);
          this.files.set(c.key,item);
          c.input.focus();
        }
      } catch(e) { this.problem=e.message || "Could not attach the file."; }
      finally {this.picking=false;cx.notify();}
    });
    cx.notify();
  }
  pulse(cx) {
    const r=this.take;
    if (!r) return;
    if (!this.current(r.key) || window()?.visible===false) return this.cancel(cx);
    if (!r.id || r.finishing) return;
    if (Date.now()-r.start>=58000) return this.cancel(cx,"Recording limit reached. Try a shorter message.");
    cx.spawn(async ()=>{try {await this.helper(["--mic-pulse",r.id]);} catch {}});
    cx.notify();
  }
  cancel(cx,reason="") {
    const r=this.take;
    this.take=null; this.problem=reason;
    if (r?.id) cx.spawn(async ()=>{try {await this.helper(["--mic-cancel",r.id]);} catch {}});
    cx.notify();
  }
  mic(c,cx) {
    if (this.picking || c.sending || !this.current(c.key)) return;
    if (this.take) {
      const r=this.take;
      if (r.key!==c.key || !this.current(c.key)) return this.cancel(cx);
      if (!r.id || r.finishing) return;
      r.finishing=true;
      cx.spawn(async cx=>{
        try { await this.helper(["--mic-finish",r.id]); }
        catch {if (this.take===r) this.cancel(cx,"Could not finish recording. Try again.");}
      });
      cx.notify(); return;
    }
    this.open=null; this.problem="";
    const r={key:c.key,start:Date.now()};
    this.take=r;
    cx.spawn(async cx=>{
      try {
        r.id=(await this.helper(["--ticket"])).id;
        if (this.take!==r || !this.current(c.key)) return;
        const result=await this.helper(["--dictate",r.id],190000);
        if (this.take!==r || !this.current(c.key) || !result.text) return;
        const before=c.input.value();
        const range=c.input.selected_range();
        const space=range.start && !/\s/.test(before[range.start-1]) ? " " : "";
        c.input.replace(space+result.text);
        c.input.focus();
      } catch(e) { if (this.take===r) this.problem=e.message || "Dictation failed."; }
      finally {if (this.take===r) this.take=null;cx.notify();}
    });
    cx.notify();
  }
  attach(c,t) {
    return icon("add-file","attach","Attach a file",t,cx=>this.pick(c,cx),!!this.file(c.key));
  }
  changed(key, input, cx) {
    const previous = this.suggestion;
    this.suggestion = null;
    const text = input.value();
    if (!key || this.open === key || !text.includes(":")) return;
    const token = shortcodeAt(text, input.selected_range());
    if (!token || !this.current(key)) return;
    if (token.glyph) {
      // Only a newly typed closing colon commits. Restoring a draft, undo
      // and pasting literal text must leave the restored characters alone.
      if (previous?.input !== input || previous.key !== key ||
          previous.token.start !== token.start || previous.token.end !== token.end - 1 ||
          previous.token.code !== token.code) return;
      insertEmoji(input, token.glyph, token);
      cx.notify();
      return;
    }
    const items = searchEmoji(token.code).slice(0, 5);
    if (items.length) this.suggestion = {key, input, token, items, at:0};
  }
  active(c) {
    const s = this.suggestion;
    if (!s || s.key !== c.key || s.input !== c.input || this.open === c.key) return null;
    const range = c.input.selected_range();
    return range.start === s.token.end && range.end === range.start ? s : null;
  }
  complete(c, action, cx) {
    const s = this.active(c);
    if (!s) {
      this.suggestion = null;
      cx.notify();
      return false;
    }
    if (action === "up" || action === "down") {
      s.at = (s.at + (action === "down" ? 1 : -1) + s.items.length) % s.items.length;
    } else {
      this.suggestion = null;
      if (action !== "escape" && this.current(c.key)) {
        insertEmoji(c.input, s.items[s.at].glyph, s.token);
        c.input.focus();
      }
    }
    cx.notify();
    return true;
  }
  suggestions(c, t) {
    const s = this.active(c);
    if (!s) return null;
    return v_flex().id("shortcodes").gap(1).p(4).rounded(9).bg(t.raised)
      .children(s.items.map(({glyph, label}, i) =>
        h_flex().id("suggest-" + i).h(27).gap(9).px(8).items_center().rounded(6)
          .cursor_pointer().accessibility_label(label).text_size(13)
          .when(s.at === i, el => el.bg(t.selected)).hover(el => el.bg(t.hover))
          .child(symbol(glyph, 19)).child(div().flex_1().truncate().child(label))
          .when(s.at === i, el => el.child(div().text_color(t.muted).child("Tab ↹")))
          .on_click((_, cx) => {
            if (s !== this.active(c)) return;
            s.at = i;
            this.complete(c, "choose", cx);
          })));
  }
  resetEmoji() {
    this.suggestion = null;
    this.open = null;
    this.pickingFor = null;
  }
  closePicker(c, cx) {
    this.resetEmoji();
    if (this.current(c.key)) c.input.focus();
    cx.notify();
  }
  choose(c, glyph, cx) {
    if (this.open !== c.key || !this.current(c.key) || !glyph) return;
    c.input.replace(glyph);
    this.closePicker(c, cx);
  }
  right(c,t) {
    const on = this.open === c.key;
    const picker = icon("insert-emoji","smile","Insert emoji",t,cx=>{
      if (on) return this.closePicker(c, cx);
      this.suggestion = null;
      this.open = c.key;
      this.pickingFor = c;
      this.results = [];
      this.start = 0;
      this.search.set_value("");
      cx.timer.after(5, () => { if (this.open === c.key) this.search.focus(); });
      cx.notify();
    }, on);
    return h_flex().flex_none().items_center().gap(1)
      .child(Popup.new("compose-emoji",picker).size(32).anchor("bottom_right")
        .when(on,el=>el.content(this.grid(c,t))))
      .when(!c.saving && window()?.platform === "linux", el=>el.child(icon("dictate",this.take ? "stop-recording" : "mic",
        this.take ? "Finish dictation" : "Dictate with private Whisper",t,cx=>this.mic(c,cx),!!this.take)));
  }
  extra(c,t) {
    const f=!c.saving && this.file(c.key), r=this.take;
    const paste = f && this.pastes.get(f);
    const line=v_flex().gap(4);
    if (f) line.child(h_flex().items_center().gap(6).p(5).rounded(8).bg(t.raised)
      .when(!!paste?.preview, el => el.child(image("private-room/paste-" + paste.id + ".png")
        .w(paste.preview.w).h(paste.preview.h).rounded(5)))
      .child(div().text_size(13).flex_1().truncate().child(f.name))
      .child(div().text_size(12).text_color(t.muted).child(Math.ceil(f.bytes/1024)+" KiB"))
      .child(icon("remove-file","dismiss","Remove file",t,cx=>{
        if(!c.sending){ this.clear(c.key,f,cx); cx.notify(); }
      })));
    if (r) line.child(h_flex().items_center().gap(8).text_size(13)
      .child(div().flex_1().child(r.finishing ? "Transcribing…" :
        "Recording · "+Math.floor((Date.now()-r.start)/1000)+"s · Stop to transcribe with private Whisper"))
      .child(icon("cancel-dictation","dismiss","Cancel dictation",t,cx=>this.cancel(cx))));
    if (this.problem) line.child(h_flex().items_center().text_size(12)
      .child(div().flex_1().child(this.problem))
      .child(icon("dismiss-error","dismiss","Dismiss",t,cx=>{this.problem="";cx.notify();})));
    return (r || f || this.problem) ? line : null;
  }
  grid(c, t) {
    const filtering = !!this.search.value().trim();
    const found = this.results.slice(this.start, this.start + 48);
    const items = filtering ? found :
      pages[this.page][1].split(" ").map(glyph => ({glyph, label:glyph}));
    const pageButton = (label, step) => div().id("emoji-page" + step).p(5).rounded(6)
      .cursor_pointer().hover(el => el.bg(t.hover)).child(label)
      .on_click((_, cx) => { this.start += step; this.search.focus(); cx.notify(); });
    return v_flex().id("emoji-grid").key_context("CerebroEmojiPicker")
      .on_action("emoji-close", (_,cx) => { cx.stop_propagation(); this.closePicker(c,cx); })
      .on_mouse_down_out((_,cx)=>{this.open=null;this.pickingFor=null;cx.notify();})
      .on_mouse_down("left",(_,cx)=>cx.stop_propagation())
      .w(286).p(10).gap(6).rounded(12).shadow_md().bg(t.background)
      .border_1().border_color(t.border)
      .child(div().px(8).py(6).rounded(8).bg(t.raised)
        .child(Input.new(this.search).w_full().text_size(14).text_color(t.foreground)))
      .when(!filtering, el => el.child(h_flex().gap(3).children(pages.map(([title],i)=>div().id("group"+i)
        .text_size(12).px(7).py(5).rounded(6).cursor_pointer()
        .text_color(t.foreground).when(i===this.page,b=>b.bg(t.selected))
        .hover(b=>b.bg(t.hover)).child(title)
        .on_click((_,cx)=>{this.page=i;this.search.focus();cx.notify();})))))
      .when(filtering, el => el.child(h_flex().items_center().gap(6).text_size(12)
        .child(div().flex_1().truncate().text_color(t.muted)
          .child(found[0]?.label || "No matching emoji"))
        .when(this.start > 0, row => row.child(pageButton("Back", -48)))
        .when(this.start + 48 < this.results.length, row => row.child(pageButton("Next", 48)))))
      .child(h_flex().flex_wrap().gap(1).children(items.map(({glyph,label},i)=>
        h_flex().id("emoji"+i).size(32).items_center().justify_center().cursor_pointer()
          .rounded(8).hover(b=>b.bg(t.hover)).accessibility_label(label).tooltip(label)
          .when(filtering && !i, b=>b.bg(t.selected)).child(symbol(glyph,22))
          .on_click((_,cx)=>this.choose(c, glyph, cx)))));
  }
}
