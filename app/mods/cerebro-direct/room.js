// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div } from "gpui-kit";
import { h_flex, v_flex, InputState, Textarea, TextareaState } from "gpui-base";
import { appHome, pickFiles, readTextFile, run, spaces, writeTextFile } from "herdr";
import { matrixLink } from "./conversation.js";
import { matchCount, RoomSearch } from "./timeline.js";

export function panelTitle(t,id,title,close) {
  return h_flex().h(44).px(8).gap(5).items_center().flex_none().border_b_1().border_color(t.border)
    .child(h_flex().id(id+"-back").size(32).rounded(7).items_center().justify_center()
      .cursor_pointer().hover(s=>s.bg(t.hover)).tooltip("Back").accessibility_label("Back")
      .on_click((_,cx)=>close(cx)).child(div().text_size(25).child("‹")))
    .child(div().flex_1().min_w(0).truncate().font_semibold().text_size(15).child(title));
}

export class RoomFind extends RoomSearch {
  constructor(host) {
    super(host,InputState.new({placeholder:"Find in room"}));
  }
  render(t,d) {
    const s = this.state, at = s.hits.indexOf(s.event);
    const label = s.step || s.busy ? "Searching…" : !this.input.value().trim() ?
      "Message text" : matchCount(s,d);
    const button = (id,title,fn) => this.host.view.button("find-"+id,title,(_,cx)=>fn(cx),t);
    return h_flex().px(14).py(6).gap(6).flex_none().items_center().flex_wrap()
      .on_key_down((e,cx) => {
        if (e.key==="escape") { cx.stop_propagation(); this.close(cx); }
      })
      .child(div().min_w(110).flex_1().child(this.host.view.box(this.input,t)))
      .child(div().text_size(12).text_color(t.muted).child(label))
      .child(button("older",at<=0 && d.more && !d.offline ? "Search earlier" : "Older",
        cx=>this.move(-1,cx)))
      .child(button("newer","Newer",cx=>this.move(1,cx)))
      .child(button("close","Done",cx=>this.close(cx)));
  }
}

export class RoomSettings {
  constructor(host,call) {
    this.host=host;
    this.call=call;
    this.name=InputState.new({placeholder:"Room name"});
    this.topic=TextareaState.new({placeholder:"Topic",rows:2});
    this.topic.set_soft_wrap(true);
  }
  async layout(key) {
    if (this.pref?.key === key) return;
    const pref = this.pref = {key};
    if (!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(key)) return;
    pref.path = appHome()+"/private-room/replies-"+key+".json";
    try {
      pref.raw = await readTextFile(pref.path);
      pref.grouped = pref.raw === "true";
      pref.ready = true;
    } catch { pref.error = "Couldn’t read the local thread layout."; }
  }
  setGrouped(grouped,cx) {
    const p = this.pref;
    if (!p?.ready || this.busy || !this.current(p.key) || p.grouped === grouped) return;
    this.busy = true;
    this.notice = "";
    cx.spawn(async cx => {
      try {
        const raw = JSON.stringify(grouped);
        await writeTextFile(p.path,raw,p.raw);
        p.raw = raw;
        p.grouped = grouped;
        this.host.view.heights.clear();
      } catch {
        this.notice = "Couldn’t save the thread layout. Reopen this room and try again.";
      } finally { this.busy = false; cx.notify(); }
    });
  }
  open(d,cx) {
    if (this.busy || !d.details) return;
    this.key=d.key;
    this.wasGrouped = this.pref?.grouped;
    this.original=d.details;
    this.name.set_value(d.details.name);
    this.topic.set_value(d.details.topic);
    this.notice="";
    this.remove=false;
    this.file=null;
    cx.notify();
  }
  current(key) {
    return key && key===this.key && key===this.host.data.key && this.host.here();
  }
  async ticket(body) {
    const file=await this.call("--ticket");
    await writeTextFile(file.dir+"/"+file.id+".draft",JSON.stringify(body),null);
    return file.id;
  }
  pick(cx) {
    const key=this.key;
    if (this.busy || !this.current(key)) return;
    this.busy=true; this.notice=""; this.remove=false;
    cx.spawn(async cx=>{
      try {
        const paths=await pickFiles({prompt:"Select room image",multiple:false});
        if (!paths?.length || !this.current(key)) return;
        const file=await this.call("--file",await this.ticket({path:paths[0]}));
        if (this.current(key)) this.file=file;
      } catch(e) { this.notice=e.message; }
      finally { this.busy=false; cx.notify(); }
    });
  }
  update(field,cx) {
    const h=this.host, key=this.key, {room,title}=h.data;
    if (this.busy || !this.current(key) || h.data.offline || h.sending) return;
    const value=field==="avatar" ? undefined : this[field].value();
    if (value!==undefined && value===this.original[field]) return;
    const body={room,key,field,previous:this.original[field],value};
    if (field==="avatar") {
      if (!this.file && !this.remove) return;
      body.file=this.file; body.remove=this.remove;
    }
    this.notice="Saving…"; this.busy=true; cx.notify();
    cx.spawn(async cx=>{
      try {
        while (h.pending) await cx.sleep(40);
        const ticket=await this.ticket(body);
        if (!this.current(key) || h.data.offline) throw Error("Conversation changed. Reopen room settings.");
        const result=await this.call("--panel","room-update",...h.place,ticket);
        if (!result.saved) throw Error("Check the setting before trying again.");
        if (!this.current(key)) return;
        if (field==="name" && spaces().some(s=>s.id===h.place[0] && s.name===title))
          run("space.rename",{id:h.place[0],name:value.trim()});
        if (field==="avatar") { this.remove=false; this.file=null; }
        this.notice="Saved. Reopen room settings to see the latest values.";
        this.original={...this.original,[field]:field==="avatar" ? null : value};
        h.load("state","",cx);
      } catch(e) { this.notice=e.message; }
      finally { this.busy=false; cx.notify(); }
    });
  }
  render(t,d,avatar) {
    const view=this.host.view;
    const button=(id,label,fn)=>view.button("room-"+id,label,(_,cx)=>fn(cx),t);
    const copy=(id,label,value)=>button(id,label,cx=>{
      cx.write_to_clipboard(value); this.notice="Copied"; cx.notify();
    });
    const close=cx=>{
      if (this.busy) return;
      this.key = null;
      cx.notify();
      // Wait for the new thread previews and date labels before following.
      if (this.wasGrouped !== this.pref?.grouped && view.following) {
        cx.timer.after(100, cx=>{
          if (!this.key && this.host.data.key === d.key && this.host.shown() &&
              !this.host.find.state && view.following && !view.waiting) {
            view.scrollToEnd();
            cx.notify();
          }
        });
      }
    };
    const allowed=field=>!d.offline && d.details[field+"Allowed"];
    const editor=(field,title,control)=>v_flex().gap(7).flex_none()
      .child(div().font_semibold().child(title))
      .child(allowed(field) ? h_flex().items_center().gap(10)
        .child(div().flex_1().min_w(0).child(control))
        .child(button(field,"Save "+field,cx=>this.update(field,cx)))
        : div().text_color(t.muted).child(d.details[field] || "None"));
    const editPhoto=allowed("avatar");
    const pref = this.pref?.key === d.key && this.pref;
    return v_flex().size_full().min_h(0).bg(t.background).text_color(t.foreground).text_size(14)
      .on_key_down((e,cx)=>{if (e.key==="escape") {cx.stop_propagation();close(cx);}})
      .child(panelTitle(t,"room","Room info",close))
      .child(v_flex().id("room-details").overflow_y_scrollbar().flex_1().min_h(0).p(16).gap(16)
        .child(h_flex().items_center().gap(9).child(avatar)
          .child(div().flex_1().min_w(0).text_size(16).font_semibold().child(d.title)))
        .when(!!d.account,el=>el.child(div().text_color(t.muted).child(d.account)))
        .child(div().text_color(t.muted).child(d.room))
        .child(h_flex().gap(8).flex_wrap()
          .child(copy("link","Copy link",matrixLink(d.room)))
          .child(copy("id","Copy room ID",d.room)))
        .child(div().text_color(t.muted).child((d.details.members ? d.details.members+" joined  ·  " : "")+
          (d.encrypted ? "Encrypted messages" : "Unencrypted messages")))
        .child(v_flex().gap(7).flex_none()
          .child(div().font_semibold().child("Threads"))
          .child(div().text_color(t.muted).child(pref?.error ||
            "Show every message in time order, or open threads from a preview under the first message."))
          .when(!!pref?.ready, el=>el.child(h_flex().gap(8)
            .child(view.button("timeline","Timeline",(_,cx)=>this.setGrouped(false,cx),t,!pref.grouped))
            .child(view.button("grouped","Grouped",(_,cx)=>this.setGrouped(true,cx),t,pref.grouped)))))
        .child(div().child(d.offline ? "Offline. Reconnect to edit room settings." :
          !editPhoto && !allowed("name") && !allowed("topic") ?
            "Your role can view these settings. A room administrator can change them." :
            "Changes apply to everyone. Matrix servers can read the name, topic and avatar."))
        .when(editPhoto,el=>el.child(h_flex().gap(8).flex_wrap()
          .child(button("image","Change avatar…",cx=>this.pick(cx)))
          .when(!!d.details.avatar && !this.file && !this.remove,el=>el.child(
            button("remove","Remove avatar",cx=>{this.remove=true;cx.notify();})))
          .when(!!this.file || this.remove,el=>el
            .when(!!this.file,el=>el.child(div().truncate().child(this.file.name)))
            .child(button("apply",this.remove?"Confirm removal":"Save avatar",cx=>this.update("avatar",cx)))
            .child(button("cancel","Cancel",cx=>{this.file=null;this.remove=false;cx.notify();})))))
        .child(editor("name","Room name",view.box(this.name,t)))
        .child(editor("topic","Topic",div().p(12).rounded(9).border_1().border_color(t.input)
          .child(Textarea.new(this.topic).w_full().text_size(14).text_color(t.foreground)))))
      .when(!!this.notice,el=>el.child(div().p(16).flex_none().text_color(t.muted).child(this.notice)));
  }
}
