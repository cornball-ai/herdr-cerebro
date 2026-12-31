// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import Settings from "./settings.js";
import { symbol } from "./emoji.js";
import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState } from "gpui-base";
import { appHome, checking, closeOverlay, exec, openOverlay, props, run,
  setShared, spaces, theme, updates, writeTextFile } from "herdr";

const helper = () => appHome() + "/private-room/helper";
const icon = name => svg("mods/workspace-chrome/" + name + ".svg").size(15).flex_none();
const choices = [
  ["public","Public rooms","Use the homeserver for public, unencrypted rooms only."],
  ["all","Include private rooms","Share eligible links from private and encrypted chats with your homeserver."],
  ["local","On request","Show embedded cards. Ask before loading missing details."],
  ["off","Off","Show just the message and its links."]
];

async function request(op, body) {
  async function call(args) {
    const r = await exec(helper(), args, {timeout:55000});
    if (r.code) throw Error("Reopen Cerebro to refresh the Matrix helper.");
    const result = JSON.parse(r.stdout);
    if (result.error) throw Error(result.error);
    return result;
  }
  let token = "";
  if (body) {
    const ticket = await call(["--ticket"]);
    token = ticket.id;
    await writeTextFile(ticket.dir+"/"+token+".draft",JSON.stringify(body),null);
  }
  return call(["--panel","settings","matrix",op,token]);
}

function button(t,id,label,click,selected=false) {
  return h_flex().id(id).flex_none().items_center().h(32).rounded(8).px(11)
    .cursor_pointer().accessibility_label(label).font_medium()
    .bg(selected ? t.selected : t.raised).text_color(t.foreground)
    .hover(s=>s.bg(t.hover)).on_click(click).child(label);
}

// Keep the machine menu and stock settings available on both sidebar widths.
function footer(t) {
  const machine=spaces().find(s=>s.active)?.machine;
  const label=machine || "This computer";
  const item = (id,tip,action) => h_flex().id(id).h(28).gap(6).rounded(7)
    .cursor_pointer().items_center().justify_center().text_color(t.muted)
    .tooltip(tip).accessibility_label(tip).hover(s=>s.bg(t.hover).text_color(t.foreground))
    .on_mouse_down("left",(_,cx)=>cx.stop_propagation()).on_click(action);
  const {app,mode}=updates();
  const dot=app.ready || (app.available && !(mode==="auto" && app.downloading));
  return h_flex().size_full().items_center().px(5).gap(3).text_size(12.5)
    .border_t(1).border_color(t.border)
    .child(item("machine",label,()=>openOverlay({mod:"sheet-side",kind:"popup",
      width:220,height:320,props:{menu:"machines"}})).min_w(0).flex_1().overflow_hidden()
      .child(icon(machine?"server":"monitor")).child(div().min_w(0).truncate().child(label)))
    .child(item("preferences","Settings",()=>openOverlay({
      mod:"cerebro-matrix",kind:"dialog",width:880,props:{section:"look"}
    })).relative().size(26)
      .flex_none().child(icon("settings")).when(!!dot,el=>el.child(div().absolute()
        .top(3).right(3).size(5).rounded_full().bg(t.accent))));
}

class MatrixPage {
  constructor(cx) {
    this.overlay=props()?.overlay;
    this.data={accounts:[]};
    this.page=props()?.verify ? "devices" : "accounts";
    this.deviceSlot=props()?.slot;
    this.deviceSequence=0;
    this.notice="";
    this.server=InputState.new({placeholder:"Server name or HTTPS address"});
    this.server.on("change",(_,cx)=>{ this.found=null; this.notice=""; cx.notify(); });
    this.server.on("submit",(_,cx)=>this.discover(cx));
    if (checking()) return;
    cx.timer.after(30,cx=>this.update("list",null,cx));
    cx.timer.every(1200,cx=>{
      if (this.data.pending) this.update("list",null,cx);
      else if (this.visible() && this.page==="devices") this.checkDevice(cx);
    });
  }
  update(op,body,cx) {
    if (this.busy) return;
    this.busy=op; this.notice=""; this.confirm=null;
    cx.notify();
    cx.spawn(async cx=>{
      let added;
      try {
        const data=await request(op,body);
        if (data.switched) {
          this.found=null;
          this.adding=false;
          this.data=await request("list");
          setShared("cerebro.account-change",Date.now());
          this.notice="Default changed. Open rooms keep their original accounts.";
        } else {
          const completed=this.data.pending && !data.pending;
          this.data=data;
          added=data.addedSlot;
          if (op==="discover" && body.server===this.server.value().trim()) this.found=data.found;
          if (op==="login") this.found=null;
          if (completed || data.message) this.adding=false;
          if (completed || data.message) setShared("cerebro.account-change",Date.now());
          this.notice=data.message || "";
          if (op==="links") setShared("cerebro.links-change",Date.now());
        }
      } catch(e) { this.notice=e.message || "Could not open Matrix settings."; }
      finally {
        this.busy="";
        if (added) this.afterLogin(added,cx);
        cx.notify();
      }
    });
  }
  afterLogin(slot,cx) {
    if (this.visible() && this.page==="accounts" && this.data.accounts.some(a=>a.id===slot))
      this.showDevices(slot,cx);
  }
  discover(cx) {
    const server=this.server.value().trim();
    if (server && !this.data.pending) this.update("discover",{server},cx);
  }
  close() { if (this.overlay) closeOverlay(this.overlay); }
  rooms() { this.close(); run("mod.open",{name:"cerebro-direct"}); }
  accounts(t) {
    const d=this.data;
    const out=v_flex().gap(11).min_w(0);
    for (const a of d.accounts) {
      const active=a.id===d.active;
      const verify=a.verifying || a.trusted===false;
      const state=a.verifying ? "Verification in progress" :
        a.trusted===false ? "Not verified" : a.trusted===true ? "Verified" : "";
      out.child(h_flex().gap(12).items_center().p(12).rounded(10)
        .border_1().border_color(active?t.accent:t.border)
        .child(v_flex().min_w(0).flex_1().gap(4)
          .child(div().font_semibold().text_size(15).truncate().child(a.user))
          .child(div().text_color(t.muted).truncate().child(a.server))
          .when(!!a.status, el=>el.child(div().text_color(t.muted)
            .child([a.status,state].filter(Boolean).join(" · ")))))
        .child(button(t,"devices-"+a.id,verify?"Verify device":"Devices",(_,cx)=>{
          this.showDevices(a.id,cx);
        },verify))
        .child(active ? button(t,"rooms","Default · Open rooms",()=>this.rooms(),true) :
          button(t,"use-"+a.id,"Make default",(_,cx)=>this.update("switch",{id:a.id,active:d.active},cx))));
    }
    if (d.pending) return out.child(h_flex().items_center().gap(12)
      .child(div().flex_1().child("Finish signing in with your browser."))
      .child(button(t,"cancel","Cancel",(_,cx)=>this.update("cancel",null,cx))));
    if (d.accounts.length && !this.adding)
      return out.child(h_flex().child(button(t,"add","+  Add account",(_,cx)=>{
        this.adding=true; this.notice=""; cx.notify(); cx.timer.after(50,()=>this.server.focus());
      }))).child(div().text_color(t.muted).child("All signed-in accounts sync together. The default is used for new rooms, link preview settings and mirroring."));
    const row=h_flex().gap(8).items_center()
      .child(Input.new(this.server).flex_1().min_w(0).h(36).px(10).rounded(8)
        .border_1().border_color(t.border).bg(t.background).text_color(t.foreground))
      .child(button(t,"find","Continue",(_,cx)=>this.discover(cx),true));
    out.child(div().text_size(15).font_semibold().child("Add a Matrix account")).child(row);
    const f=this.found;
    if (f) {
      const start=method=>(_,cx)=>this.update("login",{server:f.server,method},cx);
      out.child(div().text_color(t.muted).child("Sign in at "+f.server));
      if (f.oauth) out.child(button(t,"oauth","Sign in with browser",start("oauth"),true));
      if (f.sso) out.child(button(t,"sso","Single sign-on",start("sso")));
      if (!f.sso && !f.oauth) out.child(f.password ?
        "Password-only server. You can add this account in Cerebro Rust Preview with Cerebro closed." :
        "This server does not offer browser sign-in.");
    }
    if (d.accounts.length) out.child(h_flex().child(button(t,"back","Cancel",(_,cx)=>{
      this.adding=false; this.found=null; this.notice=""; cx.notify();
    })));
    return out;
  }
  previews(t) {
    const out=v_flex().gap(9);
    const d=this.data;
    const current=d.accounts.find(a=>a.id===d.active);
    if (!current) return out.child("Select a Matrix account first.");
    out.child(div().text_color(t.muted).child(current.user));
    for (const [mode,title,details] of choices) {
      const on=mode===d.mode;
      const confirm=this.confirm===mode;
      out.child(h_flex().id("mode-"+mode).items_center().gap(12).p(12).rounded(9)
        .border_1().border_color(on?t.accent:t.border).cursor_pointer().hover(s=>s.bg(t.hover))
        .on_click((_,cx)=>{
          if (on || this.busy) return;
          if (mode==="all" && !confirm) { this.confirm=mode; cx.notify(); return; }
          this.update("links",{active:current.id,mode},cx);
        })
        .child(div().size(14).rounded_full().border_1().border_color(on?t.accent:t.muted)
          .when(on,el=>el.bg(t.accent)))
        .child(v_flex().flex_1().min_w(0).gap(4)
          .child(div().font_semibold().child(confirm ? "Click again to share private links" : title))
          .child(div().text_color(t.muted).child(details))));
    }
    return out;
  }
  showDevices(slot,cx) {
    ++this.deviceSequence;
    this.verifying=false; this.pollingDevice=false;
    this.deviceSlot=slot; this.device=null; this.page="devices";
    this.signatureWait=null;
    this.deviceError=""; this.failedStep=null;
    this.checkDevice(cx); cx.notify();
  }
  checkDevice(cx, choice, token, retry=false) {
    // Suppress duplicate dialogs while this page is visible. The heartbeat
    // expires after close and only identifies the local account slot.
    if (this.deviceSlot && this.page==="devices" && this.visible())
      setShared("cerebro.devices-open",{slot:this.deviceSlot,at:Date.now()});
    if (this.verifying || this.busy || this.page!=="devices") return;
    if (choice && choice!=="start" && token !== this.device?.verification?.token) return;
    if (choice==="start" && (!this.device?.slot || this.device.trusted!==false)) return;
    if (this.pollingDevice && !choice && !retry) return;
    if (retry) {
      if (!this.deviceSlot || choice || this.device) return;
      this.deviceError="";
      cx.notify();
    }
    const poll=++this.deviceSequence;
    this.pollingDevice=true;
    if (choice) { this.verifying=true; this.deviceError=""; this.failedStep=null; cx.notify(); }
    cx.spawn(async cx=>{
      try {
        const current=this.device;
        const body=choice ? {choice,token,slot:current.slot,user:current.user,localDevice:current.localDevice} :
          this.deviceSlot ? {slot:this.deviceSlot,retry} : null;
        const data=await request("verification",body);
        if (poll !== this.deviceSequence) return;
        if (!data.slot || (this.deviceSlot && this.deviceSlot!==data.slot))
          throw Error("Account changed. Choose the device again from Accounts.");
        this.deviceSlot=data.slot;
        const v=data.verification;
        if (v?.phase==="done" && !data.trusted) {
          if (this.signatureWait?.token!==v.token)
            this.signatureWait={token:v.token,since:Date.now()};
        } else this.signatureWait=null;
        this.device=data;
        if (data.verification?.token !== this.failedStep || !this.failedStep) this.deviceError="";
      } catch (error) {
        if (poll !== this.deviceSequence) return;
        this.failedStep=token;
        this.device=null;
        this.deviceError=error.message || "Could not check this session.";
      } finally {
        if (poll === this.deviceSequence) {
          this.pollingDevice=false;
          this.verifying=false;
          cx.notify();
        }
      }
    });
  }
  devices(t) {
    const d=this.device;
    const panel=v_flex().gap(12).min_w(0);
    if (!d) {
      const account=this.data.accounts.find(a=>a.id===this.deviceSlot);
      if (account) panel.child(div().font_semibold().child(account.user));
      panel.child(this.deviceError || "Checking this session…");
      if (this.deviceError && this.deviceSlot)
        panel.child(button(t,"retry-sync","Retry sync",(_,cx)=>this.checkDevice(cx,null,null,true)));
      return panel;
    }
    if (this.deviceError) panel.child(div().font_medium().child(this.deviceError));
    const local=d.trusted==null ? "Checking verification…" : d.trusted ? "Verified" : "Not verified";
    panel.child(div().font_semibold().child(d.user))
      .child(div().text_color(t.muted).child("This session · " + d.localDevice + " · " + local));
    const v=d.verification;
    panel.child(div().text_color(t.muted).child(d.backup ?
      "Room key backup enabled." : "Room key backup is unavailable on this device."));
    const done=v?.phase==="done";
    if (done && d.trusted) return panel.child("Device verification complete.");
    if (done && (!this.signatureWait || Date.now()-this.signatureWait.since<15000))
      return panel.child("Emoji matched. Waiting for the device signature to sync…");
    if (!v || v.phase==="cancelled" || done) {
      if (d.trusted) return panel.child("To add another device, start verification there. Keep both apps open.")
        .child("Still missing messages? Keep any device that can read them signed in. Check its key backup.");
      if (d.trusted==null)
        return panel.child("Waiting for Matrix to confirm this session. Keep both apps connected.");
      return panel.child(done ? "The signature hasn’t arrived. Check that the other session is verified before retrying." :
          "Start here. Keep a verified session for this account open in Element or another Matrix client.")
        .child("Accept the request there, then compare all 7 emoji. If neither session is verified, use your recovery key in Element first.")
        .child(button(t,"start-verify",this.verifying?"Requesting…":"Verify with another device",
          (_,cx)=>this.checkDevice(cx,"start"),true));
    }
    if (v.device) panel.child(div().font_medium().child("Other device · " + v.device));
    const act=(id,label,primary=false)=>button(t,"verify-"+id,label,
      (_,cx)=>this.checkDevice(cx,id,v.token),primary);
    const controls=h_flex().gap(8).items_center();
    if (v.phase==="request") {
      panel.child("Only accept if you just requested verification on your other device.");
      controls.child(act("accept","Compare emoji",true)).child(act("cancel","Decline"));
    } else if (v.phase==="compare" && v.emoji?.length===7) {
      panel.child("Check all 7 emoji in order on both devices. If any differ, choose They differ.");
      const row=h_flex().gap(4).items_center().flex_wrap();
      for (const [icon,name] of v.emoji) {
        row.child(v_flex().w(83).gap(7).items_center().py(12).rounded(8).bg(t.raised)
          .child(symbol(icon,32)).child(div().text_size(12).child(name)));
      }
      panel.child(row);
      controls.child(act("match","All 7 match",true)).child(act("mismatch","They differ"))
        .child(act("cancel","Cancel"));
    } else if (v.phase==="unsupported") {
      panel.child("The other device did not offer an emoji comparison.");
      controls.child(act("cancel","Decline"));
    } else if (v.phase==="confirmed") {
      panel.child("Waiting for confirmation on the other device…");
      controls.child(act("cancel","Cancel"));
    } else {
      panel.child("Continue on the other device to display the emoji.");
      controls.child(act("cancel","Cancel"));
    }
    return panel.child(this.verifying ? div().child("Updating…") : controls);
  }
  content(t) {
    const nav=h_flex().gap(6);
    for (const [id,name] of [["accounts","Accounts"],["devices","Devices"],["previews","Link previews"]]) {
      nav.child(button(t,id,name,(_,cx)=>{
        this.confirm=null; this.notice=""; this.page=id;
        if (id==="devices") this.showDevices(this.deviceSlot,cx);
        else {
          ++this.deviceSequence;
          if (id==="accounts") this.update("list",null,cx);
        }
        cx.notify();
      },this.page===id));
    }
    return v_flex().w_full().min_w(0).text_size(14).gap(16)
      .child(div().font_semibold().text_size(19).child("Matrix"))
      .child(nav)
      .child(this.page==="devices"?this.devices(t):this.page==="previews"?this.previews(t):this.accounts(t))
      .when(!!this.notice || !!this.busy,el=>el.child(div().text_size(13)
        .text_color(t.muted).child(this.notice || (this.busy==="discover"?"Checking server…":"Updating…"))));
  }
}

export default class CerebroSettings extends Settings {
  init(args,cx) {
    this.foot=props()?.foot;
    if (this.foot) return;
    super.init(args,cx);
    // Search and the room picker open Matrix directly. The gear opens Look.
    if (!props()?.section) this.section="matrix";
    if (this.section==="matrix") this.openMatrix(cx);
  }
  openMatrix(cx) {
    if (!this.matrix) {
      this.matrix=new MatrixPage(cx);
      this.matrix.visible=()=>this.section==="matrix";
    }
  }
  render(cx) {
    return this.foot ? footer(theme()) : super.render(cx);
  }
}
