// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { senderAvatar } from "./avatar.js";
import { matrixLink } from "./conversation.js";

export class MemberCard {
  constructor(host,call,data,item) {
    this.host=host;
    this.call=call;
    this.key=data.key;
    this.room=data.room;
    this.sender=item.sender;
    this.name=item.display || item.sender;
  }
  current() {
    const h=this.host;
    return h.member===this && h.data.key===this.key && h.data.room===this.room && h.here();
  }
  result(result) {
    this.bridge=null;
    this.confirm=false;
    if (result.opened) {
      this.host.member=null;
    } else if (result.command) {
      this.bridge=result;
    } else if (result.confirm) {
      this.confirm=true;
      this.notice="No direct chat found. Invite this person to a new encrypted chat?";
    }
  }
  message(cx) {
    if (this.busy || !this.current()) return;
    const create=!!this.confirm;
    this.confirm=false;
    this.busy=create ? "Creating…" : "Looking for a chat…";
    this.notice="";
    cx.notify();
    cx.spawn(async cx=>{
      try {
        const ticket=await this.host.roomSettings.ticket({
          key:this.key,room:this.room,sender:this.sender,create
        });
        if (!this.current()) return;
        const result=await this.call("--panel","member-chat",...this.host.place,ticket);
        if (this.host.member===this && (result.opened || this.current())) this.result(result);
      } catch(e) {
        this.notice=create ? "Check the room list before retrying. " + e.message : e.message;
      } finally {
        this.busy="";
        cx.notify();
      }
    });
  }
  render(t) {
    const h=this.host;
    const button=(id,label,fn,primary=false)=>h.view.button("member-"+id,label,fn,t,primary);
    const copy=value=>(_,cx)=>{
      cx.write_to_clipboard(value);
      this.notice="Copied";
      this.confirm=false;
      cx.notify();
    };
    return v_flex().w_full().rounded(12).p(12).gap(8).bg(t.raised)
      .child(h_flex().items_center().gap(10)
        .child(senderAvatar(this.name,h.data.photos?.[this.sender],t))
        .child(v_flex().flex_1().min_w(0).gap(3)
          .child(div().font_semibold().truncate().child(this.name))
          .child(div().text_size(13).child(this.sender))))
      .when(!!this.bridge,el=>el
        .child(div().text_size(13).child("No GroupMe chat found. For a known contact, paste this " +
          "command into your private chat with " + this.bridge.bot + "."))
        .child(div().font_semibold().child(this.bridge.command)))
      .when(!!this.notice,el=>el.child(div().text_size(13).child(this.notice)))
      .child(h_flex().flex_wrap().gap(6)
        .when(!!this.bridge,el=>el.child(button("command","Copy GroupMe command",
          copy(this.bridge.command),true)))
        .child(button("message",this.busy || (this.bridge ? "Check again" :
          this.confirm ? "Create encrypted chat" : "Message"),
          (_,cx)=>this.message(cx),!this.bridge))
        .child(button("copy","Copy Matrix ID",copy(this.sender)))
        .child(button("link","Copy profile link",copy(matrixLink(this.sender)))));
  }
}
