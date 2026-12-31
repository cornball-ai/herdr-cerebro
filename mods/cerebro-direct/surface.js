// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, ScrollHandle } from "gpui-base";
import { settings, checking, closeOverlay, run, exec, focused, spaces, panes, props, theme,
  writeTextFile, window, shared, setShared, openOverlay, nextCommand } from "herdr";

import { Composer } from "./composer.js";
import { RoomFind, RoomSettings, panelTitle } from "./room.js";
import { groupReplies, pageAnchor, threadDraftKey, threadSummary, roomThreads, sideWidth,
  reactionItems, ReactionEchoes } from "./timeline.js";
import { chatPane, callTools, CallPreview, findRequested, confirmation, liveCaptions, ReadMarker } from "./pane.js";
import { RoomCreator } from "./create.js";
import { MemberCard } from "./member.js";
import { Media, PictureView, callPictures, copyPicture, openPicture } from "./media.js";
import { helperPath as helper, imageClipboard } from "./desktop.js";
import { avatar, senderAvatar } from "./avatar.js";
import { Conversation, messageDraft, composeHint, roomDate, roomMatches, bubbleColors } from "./conversation.js";

const FIND_ROOM = "cerebro.find-room";
const call = (...args) => runHelper(args,55000);
async function runHelper(args, timeout=12000) {
  const r = await exec(helper(), args, { timeout });
  if (r.code !== 0) throw Error("The Matrix helper stopped. Reopen Cerebro.");
  const reply = JSON.parse(r.stdout);
  if (reply.error) throw Error(reply.error);
  return reply;
}

export default class Direct extends View {
  init(_, cx) {
    if (props()?.overlay && props().photo) {
      this.photo=new PictureView(props(),call,cx);
      return;
    }
    this.view = new Conversation(true);
    this.roomView = this.view;
    this.threadView = new Conversation(true);
    this.thread = null;
    this.drafts = new Map();
    this.find = new RoomFind(this);
    this.roomSettings = new RoomSettings(this,call);
    this.preview = new CallPreview();
    this.media = new Media((action,id) => call("--panel",action,...this.place,id), cx => {
      // Late thumbnails can grow the last bubble after the original scroll.
      if (!this.shown() || this.find.state || this.view.waiting ||
          (!this.view.following && this.view.away())) return;
      this.view.following=true;
      const key=this.data.key;
      cx.timer.after(70, cx => {
        if (this.shown() && !this.find.state && this.data.key===key &&
            this.view.following && !this.view.waiting) {
          this.view.scrollToEnd(); cx.notify();
        }
      });
    },(id,picture,menu)=>openPicture({id,picture,place:this.place},menu));
    this.reactionFocus = cx.focus_handle();
    this.echoes=new ReactionEchoes();
    this.data = {};
    this.error = "";
    this.query = InputState.new({ placeholder: "Search by name, person, link, room ID or GroupMe ID" });
    this.overlay = props()?.overlay;
    this.at = 0;
    this.listScroll = ScrollHandle.new();
    this.captionScroll = ScrollHandle.new();
    this.query.on("change", (_, cx) => {
      this.limit = 60; this.at = 0;
      if (this.data.choices?.length) this.listScroll.scroll_to_item(0);
      cx.notify();
    });
    this.query.on("submit", (_, cx) => {
      const item = this.matches()[this.at];
      if (item) this.load("open", item.key, cx);
    });
    this.draft = messageDraft(cx, "Message");
    this.draft.on("change", (_, cx) => {
      this.tools?.changed(this.composeKey(), this.draft, cx);
      cx.notify();
    });
    this.editDraft = messageDraft(cx, "Edit message");
    this.editDraft.on("change", (_, cx) => {
      if (this.editing && this.editDraft.value() !== this.editing.text)
        this.tools?.changed(this.composeKey(), this.editDraft, cx);
      cx.notify();
    });
    this.limit = 60;
    this.pending = false;
    if (checking()) return;
    this.tools = new Composer(cx,runHelper,key=>this.here() && this.composeKey()===key);
    this.draft.on("paste_other", (_, cx) => {
      if (!this.editing && this.data.compose)
        this.tools.paste({key:this.composeKey(), input:this.draft, upload:true, sending:!!this.sending}, cx);
    });
    if (this.overlay) {
      this.place = ["picker", "overlay"];
      this.accountChange=shared("cerebro.account-change");
      cx.timer.after(1, cx => this.load("list", "", cx));
      cx.timer.every(2400, cx => {
        const change=shared("cerebro.account-change");
        if (!this.pending && !this.creator && (this.data.connecting || change!==this.accountChange)) {
          this.accountChange=change;
          this.load("list","",cx);
        }
      });
      return;
    }
    // Herdr sends mod commands to all visible copies. Only the selected
    // pane may take the keyboard, even when two rooms share a tab.
    const prefix="compose:";
    cx.spawn(async () => {
      for (;;) {
        const cmd = await nextCommand();
        if (!cmd.startsWith(prefix)) continue;
        this.composeRequest={tab:cmd.slice(prefix.length),until:Date.now()+8000};
        if (this.place) this.focusComposer();
      }
    });
    cx.timer.after(180, cx => this.tick(cx));
    const directCall=()=>this.data.peer && this.data.call?.phase==="here";
    cx.timer.every(2200, cx => { if (!directCall()) this.tick(cx); });
    cx.timer.every(650, cx => { if (directCall()) this.tick(cx); });
    cx.timer.every(125, cx => {
      const d = this.data;
      if (!d.call?.preview && !this.preview.session) return;
      const visible = this.shown() && window()?.visible !== false && this.roomSettings.key !== d.key;
      this.preview.tick(visible ? d : null, cx, id =>
        runHelper(["--panel", "call-preview", "sidebar", "activity", id], 1000));
    });
    cx.timer.every(65, cx => {
      if (this.here()) this.header(cx);
      if (this.composeRequest) this.focusComposer();
      if (!this.data.items && !this.media.active) return;
      const visible = this.shown() && window()?.visible !== false;
      if (visible && this.data.items && focused()?.pane === this.roomPane &&
          findRequested(shared(FIND_ROOM),this.place,this.roomPane,Date.now())) {
        setShared(FIND_ROOM,null);
        if (!this.roomSettings.busy) {
          this.roomSettings.key = null;
          this.findRoom(cx);
        }
      }
      if (visible && this.find.state) this.find.tick(cx);
      if (visible && this.thread && this.wide) this.roomView.track(cx);
      if (visible && !this.paging && !this.find.state?.seek &&
          (!this.find.state || Date.now() >= (this.settle || 0))) this.view.track(cx);
      this.media.tick(visible,cx,this.visibleMedia);
    });
    const marker=new ReadMarker();
    cx.timer.every(180, cx => {
      const d = this.data;
      if (marker.due(this.readableRevision())) {
        this.load("state","seen:"+d.rev,cx);
        return;
      }
      if (this.find.state || this.pending || this.sending || !d.items || !this.here() ||
          window()?.visible === false || this.roomSettings.key === d.key ||
          Date.now() < (this.settle || 0)) return;
      if (this.view.waiting && !this.view.away()) { this.view.waiting = false; cx.notify(); }
      if (d.offline || this.pageError) return;
      // A short but complete thread needs no more room pages. Still allow
      // an older opening message to load, and honor explicit scrolling.
      const complete = this.thread && !this.grouped?.items[0]?.earlier;
      const step = this.view.pageStep(d,!complete);
      if (!step) return;
      this.paging = step;
      this.load("state", "pages=" + (d.pages + step) + ":", cx);
      cx.notify();
    });
  }
  shown(bind = false) {
    if (this.overlay) return true;
    // A hidden copy's timer must never bind it to a different room.
    if (!this.place && !bind) return false;
    const f = focused();
    const pane = chatPane(f, spaces(), panes(), this.roomPane || props()?.pane, this.place);
    if (!pane) return false;
    if (!this.place) {
      this.place = [f.space, f.tab];
      this.roomPane = pane.pane;
    }
    return true;
  }
  here() {
    return this.overlay || (this.shown() && focused()?.pane === this.roomPane);
  }
  focusComposer(win=window()) {
    const request=this.composeRequest;
    this.composeRequest=null;
    if (!request || request.until<Date.now() || !win?.active || win.visible===false ||
        this.overlay || this.find.state || this.roomSettings.key || this.member ||
        this.reactTo || this.tools?.pickingFor || this.dial) return;
    // Herdr selects the pane before dispatching the next mod command.
    // Once bound, cancel on navigation, even if the user soon returns.
    if (this.place && (request.tab!==this.place[1] || !this.here())) return;
    if (this.place && this.visibleInput && this.data.compose) {
      this.visibleInput.focus();
    } else if (!this.error && !this.data.choices && !this.data.reviewGroup &&
               (!this.place || this.visibleInput===undefined)) {
      // The first render can precede the initial Matrix sync. A rendered
      // room without an editor (null) must never reclaim focus later.
      this.composeRequest=request;
    }
  }
  activity(data) {
    const times = data?.activity;
    if (!times || typeof times !== "object") return;
    const key = "cerebro.matrix-activity";
    const old = shared(key) || {};
    // Only update the list for meaningful sync changes, including unbound spaces.
    const ids = Object.keys(times);
    if (ids.length !== Object.keys(old).length ||
        ids.some(id => JSON.stringify(times[id]) !== JSON.stringify(old[id])))
      setShared(key, times);
  }
  settings() {
    if (this.overlay) closeOverlay(this.overlay);
    run("mod.open",{name:"cerebro-matrix"});
  }
  readableRevision(win=window()) {
    const d=this.data;
    if (!d.rev || !d.items?.length || this.pending || this.sending || this.roomSettings.busy ||
        this.overlay || d.choices || d.reviewGroup || d.newer || this.thread || this.find.state ||
        !win?.active || win.visible===false || !this.here()) return null;
    if (!this.wide && (this.listOpen || this.member || this.roomSettings.key || this.captionPanel))
      return null;
    const view=this.roomView;
    return !view.waiting && view.scroll.viewport_size().height>0 && !view.away() ? d.rev : null;
  }
  tick(cx) {
    if (this.pending || this.sending || this.roomSettings.busy) return;
    if (this.data.choices && this.data.connecting && !this.creator &&
        this.shown() && window()?.visible !== false) this.load("list","",cx);
    if (!this.shown() || this.data.choices || window()?.visible === false ||
        (this.data.items && window()?.active === false)) {
      return;
    } else if (!this.error || Date.now() >= this.retryAt) {
      const rev = this.echoes.expired(Date.now()) ? "" : this.data.rev || "";
      const seen = rev && this.readableRevision();
      this.load("state", seen ? "seen:" + rev : rev, cx);
    }
  }
  load(action, arg, cx) {
    if (!this.place || this.sending || this.pending) return;
    if (action === "state" && this.sentTo && this.sentTo === this.data.key) arg = "pages=1:";
    if (action === "state" && this.data.pages && !arg.startsWith("pages="))
      arg = "pages=" + this.data.pages + ":" + arg;
    this.pending = true;
    const searchPage = this.find.state && this.paging;
    this.inviteAction = action === "accept" ? "Joining…" : action === "decline" ? "Declining…" : "";
    const refresh = action === "state" && !!arg;
    if (!refresh) { this.loading = true; this.error = ""; cx.notify(); }
    cx.spawn(async cx => {
      try {
        let result = await call("--panel", action, ...this.place, arg);
        if (result.opened) {
          this.creator = null;
          if (this.overlay) { closeOverlay(this.overlay); return; }
          this.query.set_value("");
          this.data = {};
          if (!this.here()) return;
          result = await call("--panel", "state", ...this.place, "");
        }
        this.activity(result);
        this.error = "";
        if (result.same) {
          this.data.photos = result.photos;
          this.data.readers = result.readers;
          this.data.topics = result.topics;
          this.data.offline = result.offline;
          this.data.call = result.call;
          this.data.compose = result.compose;
          this.data.plainChoice = result.plainChoice;
          this.data.reason = result.reason;
          return;
        }
        if (this.find.state && this.find.state.key !== result.key) this.find.close(cx);
        if (result.key && result.items) await this.roomSettings.layout(result.key);
        if (result.key && this.draftKey && result.key !== this.draftKey) {
          this.view=this.roomView;
          this.listOpen=this.fromList=false;
          for (const [key,file] of this.tools.files) this.tools.clear(key,file,cx);
          this.thread=null; this.drafts.clear();
          this.member=this.dial=null;
          this.callError = "";
          this.tools.resetEmoji();
          this.draft.set_value(""); this.editDraft.set_value(""); this.editing = null; this.attempt = null;
          this.reactTo = this.replyTo = null; this.sendError = "";
        }
        if (result.key) this.draftKey = result.key;
        const previous = result.key === this.data.key ? this.data.items : null;
        const step = previous && !result.expired && !searchPage && !this.find.state ? this.paging : 0;
        const latest = previous && (result.expired || (result.pages === 1 && this.data.pages > 1));
        const visible = items => this.thread && items ? groupReplies(items,this.thread).items : items;
        const moved = latest || (!searchPage && !this.find.state && !step &&
          this.view.arriving(visible(previous),visible(result.items)));
        if (this.find.state && !this.paging && previous?.length && !result.newer &&
            result.items?.length && previous.at(-1).event !== result.items.at(-1).event)
          this.view.waiting = true;
        if (!previous || latest) {
          this.view.armed = this.view.intent = this.view.waiting = false;
          this.view.following = true;
          this.pageError = "";
        }
        let anchor;
        if (step) {
          const displayed = this.grouped?.source === previous ? this.grouped.items : previous;
          this.view.anchor = anchor = pageAnchor(displayed,visible(result.items),step);
          this.view.following = false;
        }
        if (step || !previous || latest) this.settle = Date.now() + 400;
        result.items=this.echoes.merge(result.items,result.key,Date.now());
        this.data = result;
        if (result.items) this.media.reconcile(result.items,cx);
        if (result.items && this.reactTo)
          this.reactTo = result.items.find(r => r.event === this.reactTo.event);
        this.loading = false;
        cx.notify();
        if (result.choices && this.here()) cx.timer.after(20, () => {
          if (this.here()) this.query.focus();
        });
        if (step) {
          await cx.sleep(90);
          const row = this.view.eventRows?.get(anchor);
          if (row != null) {
            this.view.scroll.scroll_to_item(row);
            cx.notify();
            // Let GPUI apply the request before re-centering the virtual
            // window. Otherwise the old offset can select the wrong rows.
            await cx.sleep(90);
          }
          this.view.following = false;
          // A page may contain only membership changes or reactions.
          // Keep looking when the first visible message hasn't changed.
          const unchanged = previous[0]?.event === result.items[0]?.event;
          this.view.armed = this.view.intent || (step > 0 && unchanged);
          cx.notify();
        }
        if ((moved || (result.key && this.sentTo===result.key)) && result.items?.length) {
          this.sentTo=null;
          await cx.sleep(90);
          if (!this.find.state) this.view.scrollToEnd();
        }
      } catch (e) {
        if (this.creator && action === "open") {
          this.creator.notice = e.message || "Room created. Try opening it again after sync.";
        } else if (this.paging && this.data.items) {
          this.pageError = "History unavailable. Refresh to retry.";
        } else {
          this.error = e.message || "Unable to read this conversation.";
          this.find.close(cx);
          this.retryAt = Date.now() + 12000;
          this.data = {};
        }
      } finally { this.paging = 0; this.pending = false; this.loading = false; cx.notify(); }
    });
  }
  plain(d, cx) {
    if (!this.here() || this.pending || this.sending || this.data.key !== d.key) return;
    if (!d.compose && this.confirmPlain !== d.key) {
      this.confirmPlain = d.key;
      this.plainReady = Date.now()+700;
      cx.timer.after(8000, cx => { this.confirmPlain = null; cx.notify(); });
      cx.notify();
      return;
    }
    if (!d.compose && Date.now() < this.plainReady) return;
    this.confirmPlain = null;
    this.pending = true;
    cx.spawn(async cx => {
      try {
        await call("--panel",d.compose ? "plain-off" : "plain-on",...this.place,d.key);
      } catch (e) { this.sendError = e.message; }
      finally { this.pending=false; this.load("state","",cx); cx.notify(); }
    });
  }
  audio(op, d, cx) {
    if (!this.here() || this.data.key !== d.key || this.callBusy || d.offline) return;
    this.dial = null;
    const target = d.call?.id || d.key;
    this.callBusy = true;
    this.callError = "";
    cx.notify();
    cx.spawn(async cx => {
      try {
        await call("--panel", "audio", ...this.place, op + ":" + target);
        setShared("cerebro.call-wake", Date.now());
        if (this.data.key === d.key) this.data.call = {phase:op === "decline" ? "join" : "here"};
      } catch (e) {
        if (this.data.key === d.key) this.callError = e.message || "Could not start audio.";
      } finally {
        this.callBusy = false;
        this.tick(cx);
        cx.notify();
      }
    });
  }
  audioActions(t,d) {
    if (!d.key || d.offline || !d.encrypted || !d.call) return [];
    const phase = d.call.phase;
    if (this.callBusy) return [div().text_color(t.muted).child("Connecting…")];
    if (phase === "incoming") return [
      this.view.button("answer","Answer",(_,cx)=>this.audio("answer",d,cx),t,true),
      this.view.button("decline","Decline",(_,cx)=>this.audio("decline",d,cx),t)
    ];
    const dial=this.dial;
    const confirm=confirmation(d,dial,this.callBusy,this.width);
    if (!confirm) return [];
    const hint=dial.video ? "Mic and camera off" : "Mic off";
    return [h_flex().w_full().min_w(0).justify_end().items_center().gap(8).pr(confirm.pad)
      .when(this.width>455,el=>el.child(div().text_color(t.muted).text_size(13).child(hint)))
      .child(this.view.button("cancel-call","Cancel",(_,cx)=>{this.dial=null;cx.notify();},t))
      .child(this.view.button("place-call",confirm.label,(_,cx)=>{
        if (this.dial===dial && confirmation(this.data,dial,this.callBusy,this.width))
          this.audio(phase,this.data,cx);
      },t,true).tooltip(hint))];
  }
  transcriptCard(t,d,item) {
    if (!item.transcript?.length || !item.event || !d.peer || !d.encrypted || item.edit) return null;
    return () => v_flex().gap(5).min_w(0)
      .child(div().font_semibold().child("Voice call"))
      .child(div().text_color(t.muted).text_size(12).child(item.transcript.length+" turns · "+d.title))
      .child(this.view.button("transcript-"+item.event,"Show transcript",(_,cx)=>{
        cx.stop_propagation();
        if (d.key!==this.data.key || (this.thread && !this.showThread(null,cx))) return;
        this.listOpen=false;
        this.find.close(cx);
        this.record={key:d.key,event:item.event};
        cx.notify();
      },t));
  }
  captions(t,d,live,saved) {
    const rows=saved ? saved.transcript : live.captions;
    const id=saved?.event || live.session;
    if (this.captionId!==id) {
      this.captionId=id;
      this.captionScroll.scroll_to_item(0);
      this.captionSequence=null;
    }
    if (!saved && this.captionSequence!==live.sequence) {
      this.captionScroll.scroll_to_item(rows.length-1);
      this.captionSequence=live.sequence;
    }
    const column=v_flex().id("caption-lines").flex_1().min_h(0).gap(10).p(12)
      .overflow_y_scrollbar().track_scroll(this.captionScroll);
    for (const turn of rows) {
      const mine=turn.side==="caller";
      const {fill,ink}=bubbleColors(t,mine);
      column.child(h_flex().w_full().flex_none().when(mine,el=>el.justify_end())
        .child(v_flex().min_w(0).max_w(300).gap(3).rounded(14).px(12).py(9)
          .bg(fill).text_color(ink)
          .child(div().truncate().text_size(12).font_semibold()
            .child(mine?"You · as heard by "+d.title:d.title))
          .child(div().min_w(0).when(!turn.final,el=>el.opacity(0.75))
            .child(turn.text+(turn.final?"":" …")))));
    }
    return v_flex().flex_1().min_h(0)
      .child(panelTitle(t,"captions",saved?"Call transcript":"Live captions",cx=>{
        if (saved) this.record=null;
        else this.hideLive=id;
        cx.notify();
      }))
      .child(div().px(12).py(4).truncate().text_color(t.muted).text_size(12)
        .child(saved?.omitted?"Earlier turns omitted":"Transcribed by "+d.title))
      .child(column)
      .when(!!saved && d.compose && !d.offline,el=>el.child(this.view.button("call-thread",
        "Reply in thread",(_,cx)=>{if (this.showThread(saved.event,cx)) this.record=null;},t)));
  }
  header(cx) {
    const d=this.data;
    const {call:enabled,camera}=callTools(d,this.callBusy);
    if (this.dial && (!enabled || this.dial.key!==d.key || this.dial.phase!==d.call.phase)) {
      this.dial=null;
      cx.notify();
    }
    const last=shared("cerebro.room-tools");
    if (last?.pane!==this.roomPane || last.tab!==this.place[1] ||
        last.call!==enabled || last.camera!==camera)
      setShared("cerebro.room-tools",{pane:this.roomPane,tab:this.place[1],call:enabled,camera});
    const r=shared("cerebro.room-action");
    if (!findRequested(r,this.place,this.roomPane,Date.now())) return;
    setShared("cerebro.room-action",null);
    if (this.roomSettings.busy || this.member?.busy) {
      const panel=this.roomSettings.busy ? this.roomSettings : this.member;
      panel.notice="Finish the current change first.";
      cx.notify();
      return;
    }
    if (r.action==="refresh") {
      this.reactTo = null; this.sendError = ""; this.pageError = "";
      this.view.armed = this.view.intent = true;
      this.load("state","",cx);
      return;
    }
    if (!d.key || !d.items) return;
    if (r.action==="camera" || r.action==="call") {
      if (r.action==="camera" ? camera : enabled) {
        const dial=this.dial={key:d.key,phase:d.call.phase,video:r.action==="camera"};
        cx.timer.after(15000,cx=>{
          if (this.dial===dial) {this.dial=null;cx.notify();}
        });
      }
    } else {
      if (this.thread && !this.showThread(null,cx)) return;
      this.member=this.dial=null;
      this.roomSettings.key=null;
      this.listOpen=this.fromList=false;
      if (r.action==="find") this.findRoom(cx);
      else {
        this.find.close(cx);
        if (r.action==="info") this.roomSettings.open(d,cx);
        if (r.action==="threads") this.listOpen=true;
      }
    }
    cx.notify();
  }
  threadList(t,d) {
    if (this.indexed!==d.items || this.indexedTopics!==d.topics) {
      this.indexed=d.items; this.indexedTopics=d.topics;
      this.index=roomThreads(d.items,d.topics);
      this.limitThreads=40;
    }
    return v_flex().size_full().min_h(0)
      .child(panelTitle(t,"threads","Threads",cx=>{this.listOpen=false;cx.notify();}))
      .child(v_flex().id("thread-list").flex_1().min_h(0).overflow_y_scrollbar().p(8).gap(3)
        .children(this.index.slice(0,this.limitThreads).map((item,i)=>
          v_flex().id("topic-"+i).flex_none().p(12).gap(6).rounded(8).cursor_pointer()
            .hover(s=>s.bg(t.hover)).on_click((_,cx)=>this.showThread(item.root,cx))
            .child(div().font_semibold().truncate().child(item.title))
            .child(div().text_size(13).text_color(t.muted).truncate().child(item.preview))
            .child(div().text_color(t.accent).text_size(12).child(item.count))))
        .when(!this.index.length,el=>el.child(div().p(12).text_color(t.muted)
          .child("No threads in the loaded messages.")))
        .when(this.index.length>this.limitThreads,el=>el.child(this.view.button("more-topics",
          "Show more",(_,cx)=>{this.limitThreads+=40;cx.notify();},t))));
  }
  capabilities(item) {
    if (item.locked || item.tool || !item.event || !this.data.compose || this.data.offline)
      return {};
    if (this.editing) return {};
    const reply = (row,cx) => {
      this.replyTo = row; this.reactTo = null;
      this.draft.focus(); cx.notify();
    };
    if (item.bot || this.sending==="react") return {reply};
    return {
      edit: item.mine && item.editable && ((row,cx) => {
        if (this.sending || this.editing || this.tools.busy) return;
        this.tools.resetEmoji();
        this.editing = row; this.reactTo = null; this.sendError = ""; this.callError = "";
        this.editDraft.set_value(row.text);
        cx.notify();
        cx.timer.after(10, () => { if (this.editing && this.here()) this.editDraft.focus(); });
      }),
      emoji: this.data.emoji,
      open: this.reactTo?.event === item.event,
      focus: this.reactionFocus,
      close: (cx, restore) => {
        this.reactTo = null; cx.notify();
        if (restore) this.draft.focus();
      },
      react: (row,cx) => {
        this.reactTo = row; this.sendError = "";
        cx.notify();
        cx.timer.after(1, cx => { if (this.reactTo) this.reactionFocus.focus(); });
      },
      reply,
      toggle: (row,emoji,cx) => this.toggle(row,emoji,cx)
    };
  }
  composeKey() {
    const key = threadDraftKey(this.data.key,this.thread);
    return this.editing ? JSON.stringify([key, this.editing.event]) : key;
  }
  findRoom(cx) {
    if (this.thread && !this.showThread(null,cx)) return;
    this.listOpen=false;
    this.member=null;
    this.find.open(cx);
  }
  showThread(root,cx) {
    const d = this.data;
    if (!this.here() || !d.key || !d.items || this.thread===root) return false;
    if (this.editing || this.tools.busy || this.sending || this.member?.busy || this.roomSettings.busy) {
      this.sendError="Finish your current action before changing threads.";
      cx.notify();
      return false;
    }
    const old = this.thread;
    this.roomSettings.key=null;
    const key = this.composeKey();
    if (this.draft.value() || this.replyTo || this.attempt?.send)
      this.drafts.set(key,{text:this.draft.value(),reply:this.replyTo,attempt:this.attempt});
    else this.drafts.delete(key);
    if (root && !old) this.fromList=this.listOpen;
    this.listOpen=!root && this.fromList;
    this.thread = root;
    this.view = root ? this.threadView : this.roomView;
    this.reactTo = this.member = null;
    this.tools.resetEmoji();
    this.sendError = this.pageError = "";
    const saved = this.drafts.get(this.composeKey());
    this.replyTo = saved?.reply;
    this.attempt = saved?.attempt;
    this.draft.set_value(saved?.text || "");
    this.view.hovered = this.view.expanded = null;
    this.view.waiting = this.view.intent = this.view.armed = false;
    this.view.following = !!root;
    this.view.anchor = root ? null : old;
    this.settle = Date.now()+300;
    cx.notify();
    cx.timer.after(85,cx=>{
      if (this.thread!==root || this.data.key!==d.key || this.find.state) return;
      const at = this.view.eventRows?.get(old);
      if (root || at==null) this.view.scrollToEnd();
      else this.view.scroll.scroll_to_item(at);
      cx.notify();
    });
    return true;
  }
  readers(item,d,t) {
    const receipt=!item.locked && d.readers?.[item.event];
    if (!receipt?.count) return null;
    const faces=receipt.people.slice(0,3);
    const rest=receipt.count-faces.length;
    const names=receipt.people.map(p=>p.name).join(", ");
    const extra=receipt.count-receipt.people.length;
    const tip="Seen by "+(names ? names+(extra>0 ? " and "+extra+" more" : "") : receipt.count);
    return h_flex().id("seen-"+item.event).items_center().gap(2).flex_none()
      .tooltip(tip).accessibility_label(tip)
      .children(faces.map(p=>senderAvatar(p.name,d.photos?.[p.id],t,18)))
      .when(rest>0,el=>el.child(div().text_size(11).child(faces.length ? "+"+rest : tip)));
  }
  threadPreview(t,row,children,index) {
    const {count,preview} = threadSummary(children);
    const caption = count + " · " + preview;
    const readers=this.readers(children.at(-1),this.data,t);
    return h_flex().w_full().pt(3).pb(6)
      .when(row.mine,el=>el.justify_end())
      .when(!row.mine && !this.data.peer,el=>el.pl(40))
      .child(h_flex().id("open-thread-"+index).max_w(this.view.width()).min_w(0).h(34)
        .rounded(8).items_center().px(11).gap(8).text_size(13).bg(t.raised)
        .border_1().border_color(t.input).cursor_pointer().hover(s=>s.bg(t.hover))
        .tooltip(caption).accessibility_label("Open thread · " + caption)
        .on_click((_,cx)=>{ cx.stop_propagation(); this.showThread(row.event,cx); })
        .child(div().flex_none().text_color(t.accent).font_semibold().child(count))
        .child(div().flex_none().w(1).h(15).bg(t.muted))
        .child(div().min_w(0).truncate().child(preview))
        .when(!!readers,el=>el.child(readers))
        .child(div().flex_none().text_size(17).child("›")));
  }
  accessory(t) {
    const selected = this.editing || this.replyTo;
    if (!selected) return null;
    const row = h_flex().items_center().gap(5).min_w(0);
    const who = selected.mine ? "yourself" : selected.display || selected.sender || this.data.title;
    const label = this.editing ? "Editing message" : "Reply to " + who;
    return row.child(div().flex_1().min_w(0).ml(7).text_color(t.muted).text_size(13).truncate()
      .child(label + "  ·  " + selected.text.replace(/\s+/g," ").slice(0,90)))
      .child(this.view.button("cancel", "×", (_,cx) => {
        if (this.sending) return;
        if (this.editing) {
          this.editing = null; this.editDraft.set_value(""); this.sendError = "";
          cx.timer.after(10, () => { if (this.here()) this.draft.focus(); });
        } else this.replyTo = null;
        cx.notify();
      }, t));
  }
  toggle(item, emoji, cx) {
    const enabled = !item.reactions?.some(r => r.key === emoji && r.mine);
    this.submit(cx,"react",{target:item.event,emoji,enabled});
  }
  send(cx) {
    if (this.tools.busy || (this.member && this.member.key===this.data.key)) return;
    if (this.editing) {
      const text = this.editDraft.value();
      if (text.trim() && text !== this.editing.text)
        this.submit(cx,"send",{text,edit:this.editing.event,previous:this.editing.edit || null});
      return;
    }
    const text = this.draft.value();
    const file=this.tools.file(this.composeKey());
    if (text.trim() || file) this.submit(cx,"send",{text,file,thread:this.thread,reply:this.replyTo?.event || null});
  }
  submit(cx, action, data) {
    const key = this.data.key;
    const draftKey = this.composeKey();
    if (!this.here() || !key || this.sending ||
        !this.data.compose || this.data.offline) return;
    this.reaction = action==="react" ? {key,...data} : null;
    this.sending = action; this.sendError = ""; cx.notify();
    cx.spawn(async cx => {
      try {
        // Let a background refresh finish, then check the room and draft again.
        while (this.pending) await cx.sleep(40);
        const input = data.edit ? this.editDraft : this.draft;
        if (!this.here() || this.data.key !== key || this.composeKey() !== draftKey || this.data.offline ||
            !this.data.compose || (action === "send" && (input.value() !== data.text ||
            this.editing?.event !== data.edit || (!data.edit && ((this.replyTo?.event || null) !== data.reply || this.tools.file(draftKey)!==data.file)))))
          throw Error("The conversation or draft changed. Review before sending.");
        const file = await call("--ticket");
        if (!this.here() || this.data.key !== key) throw Error("Conversation changed. Send cancelled.");
        const payload = JSON.stringify({key, action, ...data});
        this.attempt ||= {};
        if (this.attempt[action]?.payload !== payload)
          this.attempt[action] = {payload, transaction:file.id};
        const packet = {key, pages:this.data.pages || 1, transaction:this.attempt[action].transaction, ...data};
        await writeTextFile(file.dir + "/" + file.id + ".draft", JSON.stringify(packet), null);
        if (!this.here() || this.data.key !== key) throw Error("Conversation changed. Send cancelled.");
        const r = await runHelper(["--panel",action,...this.place,file.id],data.file ? 250000 : 55000);
        if (!r.sent) throw Error("Send unconfirmed. Check the room.");
        delete this.attempt[action];
        if (data.edit) {
          if (this.editDraft.value() === data.text) {
            this.editing = null; this.editDraft.set_value("");
            cx.timer.after(10, () => { if (this.here()) this.draft.focus(); });
          } else this.editing = {...this.editing, edit:r.event, text:data.text};
        } else if (action === "send") {
          this.sentTo=key;
          this.tools.clear(draftKey,data.file,cx);
          if (this.replyTo?.event === data.reply) this.replyTo = null;
          if (this.draft.value() === data.text) this.draft.set_value("");
          if (this.here()) this.draft.focus();
        } else {
          this.reactTo = null;
          this.echoes.add(this.reaction,Date.now());
          this.data.items=reactionItems(this.data.items,this.data.key,this.reaction);
        }
        this.data.rev = "";
      } catch (e) {
        this.sendError = e.message || "Send unconfirmed. Your draft is still here.";
      } finally {
        this.reaction=null;
        this.sending = false; cx.notify();
        if (!this.sendError && this.here()) this.load("state", "", cx);
      }
    });
  }
  matches() {
    const query = this.query.value().trim();
    const rows=this.data.choices || [];
    if (!query) return rows;
    const matches=rows.filter(c => roomMatches(c,query));
    const exact=c=>c.label?.toLowerCase()===query.toLowerCase();
    return [...matches.filter(exact),...matches.filter(c=>!exact(c))];
  }
  picker(t, data) {
    if (this.creator) return this.creator.render(t);
    const list = this.matches();
    const invites = (data.invitations || []).filter(room => roomMatches(room,this.query.value()));
    return v_flex().flex_1().min_h(0).px(16).py(14).gap(10)
      .on_key_down((e, cx) => {
        if (e.key === "escape" && this.overlay) { closeOverlay(this.overlay); return; }
        if (!list.length || !["up","down"].includes(e.key)) return;
        cx.stop_propagation();
        this.at = (this.at + (e.key === "up" ? -1 : 1) + list.length) % list.length;
        this.limit = Math.max(this.limit, this.at + 1);
        this.listScroll.scroll_to_item(this.at);
        cx.notify();
      })
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().text_size(16).font_semibold().child("Search Matrix rooms"))
        .child(this.view.button("new-room","New room",(_,cx) => {
          if (this.pending || this.creator) return;
          if (!data.slot) { this.settings(); return; }
          this.creator = new RoomCreator(this, call);
          cx.timer.after(10, () => this.creator?.name.focus());
          cx.notify();
        },t,true))
        .child(this.view.button("refresh-search","↻",(_,cx) => this.load("list","",cx),t))
        .child(this.view.button("accounts","Accounts",()=>this.settings(),t))
        .when(!!this.overlay, el => el.child(this.view.button("close", "Esc",
          () => closeOverlay(this.overlay), t))))
      .child(div().text_color(t.muted).child(
        (data.connected>1 ? data.connected+" accounts" : data.account || "Matrix") +
        "   ·   " + list.length + " of " + data.choices.length + " rooms" +
        (data.connecting ? "   ·   Connecting…" : "") +
        (data.unavailable ? "   ·   Check unavailable accounts in Settings" : "")))
      .child(this.view.box(this.query, t))
      .when(!!this.error, root => root.child(h_flex().items_center().gap(6)
        .child(div().flex_1().text_color(t.blocked).child(this.error))
        .child(this.view.button("reload-invites","Refresh",(_,cx) => this.load("list","",cx),t))))
      .when(!!data.notice && !this.pending, root => root.child(div().text_color(t.muted).child(data.notice)))
      .when(!!invites.length, root => root.child(v_flex().max_h(162).min_h(0).gap(4)
        .child(div().font_semibold().child("Invitations"))
        .child(v_flex().id("invites").min_h(0).overflow_y_scrollbar().gap(3)
          .children(invites.map(item => h_flex().flex_none().items_center().rounded(7).gap(7).p(7).bg(t.raised)
            .child(v_flex().flex_1().min_w(0).gap(2)
              .child(div().truncate().font_semibold().child(item.label))
              .child(div().truncate().text_size(12).child((item.inviter || "Unknown inviter") +
                (item.account ? "  →  "+item.account : "")))
              .child(div().text_size(11).text_color(t.muted).truncate().child(item.room)))
            .child(this.view.button("decline-" + item.key,"Decline",(_,cx) => this.load("decline",item.key,cx),t))
            .child(this.view.button("accept-" + item.key,"Accept",(_,cx) => this.load("accept",item.key,cx),t,true)))))))
      .when(!!this.pending, el => el.child(this.inviteAction || "Opening…"))
      .child(v_flex().id("picker").min_h(0).flex_1().gap(5).overflow_y_scrollbar().track_scroll(this.listScroll)
        .when(!list.length && !invites.length, el => el.child("No joined rooms or invites match. Check the account or paste the Matrix room link."))
        .children(list.slice(0, this.limit).map((item,index) => h_flex().id(item.key).flex_none()
          .rounded(9).px(12).py(8).items_center().gap(10).bg(index === this.at ? t.selected : t.raised)
          .hover(s => s.bg(t.hover)).cursor_pointer()
          .on_click((_, cx) => this.load("open", item.key, cx))
          .child(v_flex().flex_1().min_w(0).gap(4)
            .child(div().text_size(15).font_semibold().child(item.label))
            .when(!!item.peer, el => el.child(div().text_size(13).child(item.peer)))
            .child(div().text_color(t.dim).text_size(12).truncate().child(
              (item.account ? item.account + "  ·  " : "") +
              (item.groupme ? "GroupMe · " + item.groupme + " · " : "") + item.room)))
          .when(item.unread > 0, el => el.child(div().rounded(12).px(9).py(4)
            .bg(t.solid).text_color(t.solid_foreground).child(String(item.unread))))
          .child(div().text_size(12).text_color(t.muted).child(item.encrypted ? "Encrypted" : "Unencrypted"))
          .when(!!item.latest, el => el.child(div().text_size(12).text_color(t.muted)
            .child(roomDate(item.latest))))
          .child(div().font_semibold().child(item.linked ? "Reopen  ›" : "Open  ›"))))
        .when(list.length > this.limit, el => el.child(this.view.button("more","More rooms",
          (_, cx) => { this.limit += 60; cx.notify(); }, t))));
  }
  imageCopy(item) {
    if (!imageClipboard()) return;
    const asset=item.asset;
    if (asset?.kind!=="image" || !this.media.states.get(asset.id)?.picture) return;
    const place=this.place;
    return cx=>copyPicture(cx,call,{place,id:asset.id});
  }
  render(cx) {
    const t = theme();
    if (this.photo) return this.photo.render(t,settings().zoom || 1);
    const shown = this.shown(true);
    this.visibleInput=shown && !this.data.items ? undefined : null;
    const d = !shown ? {} : this.reaction ? {...this.data,
      items:reactionItems(this.data.items,this.data.key,this.reaction)} : this.data;
    if (this.overlay) {
      const focus = focused();
      const target = focus?.pane && chatPane(focus,spaces(),panes(),focus.pane);
      return v_flex().size_full().min_h(0).rounded(12).bg(t.background).text_color(t.foreground)
        .text_size(13).border_1().border_color(t.border)
        .when(!!target, el=>el.child(h_flex().px(16).pt(12).items_center().gap(10).flex_none()
          .child(this.view.button("find-here","Find in room",()=>{
            setShared(FIND_ROOM,{space:focus.space,tab:focus.tab,pane:target.pane,at:Date.now()});
            closeOverlay(this.overlay);
          },t))
          .child(div().text_color(t.muted).truncate().child("Search messages in the current room"))))
        .child(d.choices ? this.picker(t, d) : v_flex().p(20).gap(10)
          .child(this.error || "Finding Matrix rooms…")
          .child(this.view.button("settings","Matrix settings",()=>this.settings(),t))
          .when(!!this.error, el => el.child(this.view.button("retry", "Retry",
            (_,cx) => this.load("list","",cx), t))));
    }
    const actions = this.audioActions(t,d);
    const icon=d.key && !d.choices && this.place && avatar({
      name:d.title || "Matrix",
      room:shared("cerebro.matrix-activity")?.[this.place[0]]?.[2] || {}
    },t,t.solid,36);
    if (d.reviewGroup) {
      return v_flex().size_full().bg(t.background).text_color(t.foreground).p(26).gap(16)
        .child(div().font_semibold().text_size(18).child(d.title))
        .child(div().text_color(t.muted).child(d.room))
        .child(div().child("This chat was saved as a direct message. The room now has more members."))
        .child(div().child("Everyone in the room will be able to read new messages. Your previous draft will be cleared."))
        .child(h_flex().gap(10)
          .child(this.view.button("open-group",d.offline?"Reconnect to open":"Open as group",
            (_,cx)=>{ if(!d.offline) this.load("confirm-group",d.key,cx); },t,true))
          .child(this.view.button("search","Find another room",()=>run("mod.open",{name:"cerebro-direct"}),t)));
    }
    const info=d.details && this.roomSettings.key===d.key;
    const member = this.member?.key === d.key && !d.peer && this.member;
    const find = this.find.state?.key === d.key && this.find.state;
    if (d.slot && d.items?.some(row=>row.locked))
      actions.push(this.view.button("check-keys","Check keys",()=>openOverlay({
        mod:"cerebro-matrix",kind:"dialog",width:880,
        props:{section:"matrix",verify:true,slot:d.slot}
      }),t));
    if (this.error && !d.key) actions.unshift(this.view.button("accounts","Matrix settings",
      ()=>this.settings(),t));
    if (d.plainChoice && !d.offline) actions.unshift(this.view.button("plain",
      d.compose ? "Stop sending" : this.confirmPlain === d.key ? "Allow unencrypted posts?" :
        "Enable sending",(_,cx) => this.plain(d,cx),t));
    const status = this.callError || this.sendError || this.pageError ||
      (this.paging ? (this.paging > 0 ? "Loading older messages…" : "Loading newer messages…") :
       d.expired ? "Returned to the latest messages after reconnecting." : "") || (this.reactTo ? "Matrix servers can see emoji reactions." :
      this.sending === "react" ? "Updating reaction…" : d.offline ? "Offline. Reconnecting…" :
      this.loading ? "Updating…" : d.reason ||
      (!d.encrypted ? "Unencrypted  ·  Servers can read messages in this room." :
       (d.peer ? "Encrypted" : "Encrypted group") + "  ·  " + composeHint));
    const pref = this.roomSettings.pref;
    const grouped = d.items && (this.thread || (!find && pref?.grouped && pref.key === d.key));
    if (grouped && (this.grouped?.source !== d.items || this.grouped.root !== this.thread))
      this.grouped = {source:d.items,root:this.thread,...groupReplies(d.items,this.thread)};
    if (!grouped) this.grouped = null;
    const outside = this.thread && !this.grouped?.items.length;
    const inThread=!!(this.thread && d.items);
    const list=this.listOpen && d.items;
    const live=liveCaptions(d);
    const saved=this.record?.key===d.key && this.record && d.encrypted && d.peer &&
      d.items?.find(m=>m.event===this.record.event && !m.edit && m.transcript?.length);
    if (!saved || info || member || list || inThread || find) this.record=null;
    const reading=!!this.record;
    this.captionPanel=reading || !!(live && this.hideLive!==live.session && !info && !member &&
      !list && !inThread && !find);
    if (!this.captionPanel) this.captionId=null;
    if (live && !this.captionPanel && !this.dial)
      actions.push(this.view.button("live-captions","Live captions",(_,cx)=>{
        if (this.member?.busy || this.roomSettings.busy || (this.thread && !this.showThread(null,cx))) return;
        this.member=this.record=this.roomSettings.key=null;
        this.listOpen=false;
        this.hideLive=null;
        this.find.close(cx);
        cx.notify();
      },t));
    const panel=info || member || list || inThread || this.captionPanel;
    const width=panel && sideWidth(this.width,inThread);
    this.wide=!!width;
    const main = {
      inline:true,
      items: this.grouped?.items || d.items || [], scope:threadDraftKey(d.key,this.thread), zoom:settings().zoom,
      threads: grouped && {summaries:this.grouped.summaries,topics:d.topics,
        preview:(item,children,i)=>this.threadPreview(t,item,children,i)},
      findBar: find && this.find.render(t,d),
      found: find?.event,
      latest: d.newer && (cx => { this.find.close(cx); this.load("state","pages=1:",cx); }),
      body: d.choices ? this.picker(t, d) : null,
      empty: this.error || (outside ? "This thread is outside the loaded messages. Go back to the room." :
        !shown ? "Select the local Chat tab." :
        !d.items ? "Opening conversation…" : "No recent messages."),
      showSenders: !d.peer,
      capabilities: item => ({
        room:d.room, ...this.capabilities(item), copyImage:this.imageCopy(item),
        transcript:this.transcriptCard(t,d,item),
        inThread:!!this.thread,
        thread:grouped && !this.thread && !item.thread && item.event && d.compose && !d.offline &&
          ((row,cx)=>this.showThread(row.event,cx)),
        topic: item.thread && d.topics?.[item.thread],
        member: item.sender && (cx => {
          if (!d.key || this.data.key!==d.key || this.member?.busy || this.roomSettings.busy) return;
          this.listOpen=false;
          this.roomSettings.key=null;
          this.member=new MemberCard(this,call,d,item);
          cx.notify();
        }),
        readers:this.readers(item,d,t),
        avatar: name => senderAvatar(name, d.photos?.[item.sender], t),
        attachment: item.asset && ((width,style) =>
          this.media.render(item.asset,t,width,this.view.paneHeight,style))
      }),
      accessory: !member && d.compose && this.accessory(t),
      composer: !outside && !member && d.compose && {tools:this.tools,key:this.composeKey(),upload:true,input: this.editing ? this.editDraft : this.draft,
        saving: !!this.editing, sending: this.sending === "send",
        submit: (_, cx) => this.send(cx)},
      status: member ? "Viewing a group member" : d.items && (this.thread ? "Reply in thread  ·  " : "") + status
    };
    if (d.items && (!panel || width || inThread)) this.visibleInput=main.composer?.input ?? null;
    const wrap = v_flex().size_full().min_h(0).min_w(0).bg(t.background).text_color(t.foreground)
      .text_size(14).on_size_change((size,cx)=>{
        if (size.width>0 && size.width!==this.width) {this.width=size.width;cx.notify();}
      });
    if (actions.length) wrap.child(h_flex().flex_none()
      .px(confirmation(d,this.dial,this.callBusy,this.width)?0:14).py(6).items_center().gap(8)
      .flex_wrap().children(actions));
    const pictures=callPictures(this.preview.frames(d),this.width,t);
    if (pictures) wrap.child(pictures);
    const row=h_flex().flex_1().min_h(0).w_full().items_stretch();
    if (!panel || width) {
      let room=main;
      if (inThread) {
        // Keep the room visible. Only the selected thread owns the composer.
        if (this.roomItems!==d.items) {
          this.roomItems=d.items;
          this.roomGroup=groupReplies(d.items);
        }
        room={inline:true,scope:d.key,zoom:main.zoom,items:this.roomGroup.items,
          showSenders:!d.peer,threads:{...main.threads,summaries:this.roomGroup.summaries},
          capabilities:item=>({
            transcript:this.transcriptCard(t,d,item),
            readers:this.readers(item,d,t),
            avatar:name=>senderAvatar(name,d.photos?.[item.sender],t),
            copyImage:this.imageCopy(item),
            attachment:item.asset && ((w,style)=>
              this.media.render(item.asset,t,w,this.roomView.paneHeight,style))
          })};
      }
      row.child(v_flex().id("room-surface").flex_1().min_w(0).h_full()
        .child(this.roomView.render(t,room)));
    }
    if (panel) {
      const side=v_flex().id("room-panel").min_h(0).h_full().min_w(0)
        .when(!!width,el=>el.flex_none().w(width).border_l_1().border_color(t.border))
        .when(!width,el=>el.flex_1());
      if (info) side.child(this.roomSettings.render(t,d,icon));
      else if (member) side.child(panelTitle(t,"person","Person info",cx=>{
        if (!member.busy) { this.member=null; cx.notify(); }
      })).child(v_flex().flex_1().min_h(0).overflow_y_scrollbar().p(12).child(member.render(t)));
      else if (list) side.child(this.threadList(t,d));
      else if (this.captionPanel) side.child(this.captions(t,d,live,reading && saved));
      else side.child(panelTitle(t,"thread","Thread",cx=>this.showThread(null,cx)))
        .child(v_flex().flex_1().min_h(0).child(this.threadView.render(t,main)));
      row.child(side);
    }
    const visible=new Set();
    if (!panel || width) for (const id of this.roomView.eventRows?.keys() || []) visible.add(id);
    if (inThread && !member) for (const id of this.threadView.eventRows?.keys() || []) visible.add(id);
    this.visibleMedia=visible;
    return wrap.child(row);
  }
}
