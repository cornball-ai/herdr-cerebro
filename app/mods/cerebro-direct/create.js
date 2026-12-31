// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div } from "gpui-kit";
import { h_flex, v_flex, InputState } from "gpui-base";
import { matrixLink } from "./conversation.js";

// Keep the form within the picker. Only the final Create action sends invites.
export class RoomCreator {
  constructor(host,call) {
    this.host=host;
    this.call=call;
    const {account,slot}=host.data;
    this.identity={account,slot};
    this.invitees=[];
    this.results=[];
    this.name=InputState.new({placeholder:"Room name"});
    this.person=InputState.new({placeholder:"Search by name or add @name:server"});
    this.name.on("submit",()=>this.person.focus());
    this.person.on("submit",(_,cx)=>this.find(cx));
    this.person.on("change",(_,cx)=>{ this.results=[]; this.notice=""; cx.notify(); });
  }
  back(cx) {
    if (this.busy || this.host.pending) return;
    this.host.creator=null;
    if (this.room) this.host.load("list","",cx);
    else cx.timer.after(10,()=>this.host.query.focus());
    cx.notify();
  }
  add(id,cx) {
    if (this.busy || this.room) return;
    if (id===this.identity.account) this.notice="You join as the creator.";
    else if (this.invitees.includes(id)) this.notice="Already added.";
    else if (this.invitees.length>=50) this.notice="Choose up to 50 invitees.";
    else {
      this.invitees.push(id);
      this.results=[];
      this.person.set_value("");
      this.notice="";
    }
    this.person.focus();
    cx.notify();
  }
  run(label,cx,task) {
    if (this.busy || this.host.pending || this.host.creator!==this) return;
    this.notice=""; this.busy=label; cx.notify();
    cx.spawn(async cx=>{
      try { await task(cx); }
      catch(e) { this.notice=e.message || "Check your Matrix connection."; }
      finally { this.busy=""; cx.notify(); }
    });
  }
  async request(action,body) {
    const ticket=await this.host.roomSettings.ticket({...this.identity,...body});
    if (this.host.creator!==this) throw Error("Reopen New room.");
    return this.call("--panel",action,...this.host.place,ticket);
  }
  find(cx) {
    const query=this.person.value().trim();
    if (!query || this.room || this.busy) return;
    if (/^@[^:\s]+:\S+$/.test(query)) return this.add(query,cx);
    this.run("Searching…",cx,async ()=>{
      const {users}=await this.request("room-search",{query});
      if (query!==this.person.value().trim()) return;
      this.results=users.filter(user=>!this.invitees.includes(user.id));
      if (!this.results.length) this.notice="No matches. Add a full Matrix ID instead.";
    });
  }
  create(cx) {
    if (this.busy || this.room) return;
    const name=this.name.value().trim();
    if (!name || this.person.value().trim()) {
      this.notice=!name ? "Enter a room name." : "Add the invitee or clear the search first.";
      (!name ? this.name : this.person).focus();
      cx.notify();
      return;
    }
    const invitees=this.invitees.slice();
    this.run("Creating room…",cx,async ()=>{
      const result=await this.request("room-create",{name,invitees});
      this.room=result.room;
      this.createdName=name;
    });
  }
  open(cx) {
    // A successful createRoom may precede sync. Resolve the exact room ID
    // through the standard picker so retries only open an existing room.
    this.run("Finding room…",cx,async cx=>{
      const list=await this.call("--panel","list",...this.host.place,"");
      if (this.host.creator!==this) return;
      if (list.slot!==this.identity.slot || list.account!==this.identity.account)
        throw Error("Switch back to "+this.identity.account+" to open this room.");
      const choice=list.choices.find(item=>item.room===this.room && item.encrypted &&
        item.slot===this.identity.slot && item.account===this.identity.account);
      if (!choice) throw Error("Waiting for Matrix to sync the room. Try Open room again shortly.");
      this.host.load("open",choice.key,cx);
    });
  }
  render(t) {
    const view=this.host.view;
    const button=(id,label,fn,primary)=>view.button(id,label,(_,cx)=>fn(cx),t,primary);
    const panel=v_flex().flex_1().min_h(0).p(18).gap(12)
      .on_key_down((e,cx)=>{
        if (e.key==="escape") { cx.stop_propagation(); this.back(cx); }
      })
      .child(h_flex().items_center().gap(10).flex_none()
        .child(div().flex_1().text_size(17).font_semibold().child(this.room ? "Room created" : "New room"))
        .child(button("back","Back to rooms",cx=>this.back(cx))))
      .child(div().flex_none().text_color(t.muted).child(this.identity.account))
      .when(!!this.notice,el=>el.child(div().flex_none().text_color(t.blocked).child(this.notice)));
    if (this.room) return panel
      .child(div().font_semibold().child(this.createdName))
      .child(div().child(this.room))
      .child(h_flex().gap(8)
        .child(button("copy-room",this.copied ? "Copied" : "Copy room link",cx=>{
          cx.write_to_clipboard(matrixLink(this.room)); this.copied=true; cx.notify();
        }))
        .child(button("open-room",this.busy || (this.host.pending ? "Opening…" : "Open room"),
          cx=>this.open(cx),true)));
    const person=(id,i,selected,name)=>h_flex().items_center().flex_none().gap(10)
      .child(v_flex().min_w(0).flex_1()
        .when(!!name,el=>el.child(div().font_semibold().truncate().child(name)))
        .child(div().child(id)))
      .child(selected ? button("remove-"+i,"Remove",cx=>{
        if (!this.busy) { this.invitees=this.invitees.filter(user=>user!==id); cx.notify(); }
      }) : button("add-"+i,"Add",cx=>this.add(id,cx)));
    return panel
      .child(v_flex().id("new-room-form").flex_1().min_h(0).gap(10).overflow_y_scrollbar()
        .child(div().flex_none().child("Invite only · Encrypted · History starts when each member joins"))
        .child(div().flex_none().text_color(t.muted).child("The room name is visible to the homeserver."))
        .child(div().flex_none().child(view.box(this.name,t)))
        .child(div().font_semibold().flex_none().child("Invite people and bots"))
        .child(h_flex().gap(8).items_center().flex_none()
          .child(div().flex_1().min_w(0).child(view.box(this.person,t)))
          .child(button("find-person",this.person.value().trim().startsWith("@") ? "Add by ID" : "Search",
            cx=>this.find(cx))))
        .children(this.results.map(({id,name},i)=>person(id,i,false,name)))
        .when(!!this.invitees.length,el=>el.child(div().flex_none().font_semibold().child("Selected")))
        .children(this.invitees.map((id,i)=>person(id,i,true))))
      .child(h_flex().flex_none().items_center().justify_end()
        .child(button("create-room",this.busy || (this.invitees.length ?
          "Create and invite "+this.invitees.length : "Create room"),cx=>this.create(cx),true)));
  }
}
