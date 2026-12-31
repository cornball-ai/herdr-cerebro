// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div, image, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { openOverlay, closeOverlay, notify } from "herdr";
import { imageClipboard as canCopyImage } from "./desktop.js";

// Read only pictures produced by the Matrix worker. No URL or file path
// from an event becomes an image source or a clipboard argument.
function displayPicture(pic) {
  return typeof pic?.file==="string" && /^[a-f0-9-]{36}\.png$/.test(pic.file) &&
    Number.isInteger(pic.w) && pic.w>0 && pic.w<=4096 &&
    Number.isInteger(pic.h) && pic.h>0 && pic.h<=4096;
}

export function imageSize(pic, size, zoom=1) {
  const w=Math.max(1,size.width/zoom), h=Math.max(1,size.height/zoom);
  const scale=Math.min(w/pic.w,h/pic.h,2);
  return {w:Math.max(1,Math.floor(pic.w*scale)), h:Math.max(1,Math.floor(pic.h*scale))};
}

export function openPicture(photo,menu=false) {
  const box=menu ? {kind:"popup", width:168} :
    {kind:"dialog", frame:"none", modal:true, width:1, height:1};
  openOverlay({mod:"cerebro-direct", ...box, props:{photo,menu}});
}

// Only ask for more pixels after a click. The normal bubble stays mounted
// at its old size, including when the original is a very tall screenshot.
function requestPicture(cx,call,photo,copy,done,until=Date.now()+35000,delay=180) {
  cx.spawn(async cx=>{
    try {
      const reply=await call("--panel",copy ? "copy-image" : "view-image",...photo.place,photo.id);
      if (!copy && reply.loading && Date.now()<until) {
        cx.timer.after(delay,cx=>requestPicture(cx,call,photo,false,done,until,Math.min(1200,delay*2)));
        return;
      }
      if (copy ? reply.copied!==true : !displayPicture(reply.picture))
        throw Error("Could not load this image. Try again.");
      done(cx,reply);
    } catch (e) {
      done(cx,null,e.message || "Could not load this image.");
    }
  });
}

function copyResult(reply) {
  return reply.preview ? "Preview copied" : "Image copied";
}

export function copyPicture(cx,call,photo) {
  requestPicture(cx,call,photo,true,(_,reply,error)=>{
    notify({title:error || copyResult(reply),level:error ? "error" : "info",timeout:error ? 4500 : 1400});
  });
}

export class PictureView {
  constructor({overlay,photo,menu},call,cx) {
    this.overlay=overlay;
    this.photo=photo;
    this.menu=menu;
    this.call=call;
    this.focus=cx.focus_handle();
    this.pic=displayPicture(photo.picture) ? photo.picture : null;
    this.size={width:0,height:0};
    cx.timer.after(1,()=>this.focus.focus());
    if (!this.pic) {
      this.status="Image unavailable. Refresh the room.";
      return;
    }
    if (menu || !this.pic.larger) return;
    this.status="Loading full size…";
    requestPicture(cx,call,photo,false,(cx,reply,error)=>{
      if (reply) this.pic=reply.picture;
      if (!this.copying) this.status=error || "";
      cx.notify();
    });
  }
  copy(cx) {
    if (this.copying || !canCopyImage()) return;
    this.copying=true;
    this.status="Copying…";
    cx.notify();
    requestPicture(cx,this.call,this.photo,true,(cx,reply,error)=>{
      this.copying=false;
      this.status=error || copyResult(reply);
      if (this.menu && !error) {
        closeOverlay(this.overlay);
        notify({title:this.status,timeout:1400});
      } else cx.notify();
    });
  }
  render(t,zoom) {
    const close=()=>closeOverlay(this.overlay);
    const root=v_flex().min_w(0).min_h(0).text_size(14).track_focus(this.focus)
      .on_key_down((e,cx)=>{
        if (e.key==="escape") close();
        else if (e.key==="c" && (e.modifiers.control || e.modifiers.platform) && canCopyImage())
          this.copy(cx);
        else return;
        cx.stop_propagation();
      });
    const button=(id,label,action)=>h_flex().id(id).px(12).h(34).flex_none().items_center()
      .cursor_pointer().rounded(7).accessibility_label(label)
      .hover(el=>el.bg(this.menu ? t.hover : "#34373c"))
      .on_click((_,cx)=>{cx.stop_propagation();action(cx);}).child(label);
    const copy=button("copy-image","Copy image",cx=>this.copy(cx)).tooltip("Copy image (Ctrl+C)");
    if (this.menu) return root.w_full().p(5).bg(t.raised).text_color(t.foreground)
      .when(canCopyImage(),el=>el.child(copy))
      .child(button("view-image","View image",()=>{close();openPicture(this.photo);}))
      .when(!!this.status,el=>el.child(div().p(6).text_size(12).child(this.status)));
    const size=this.pic && imageSize(this.pic,this.size,zoom);
    return root.size_full().bg("#111214").text_color("#ffffff")
      .child(h_flex().w_full().flex_none().items_center().p(6).gap(6)
        .child(div().flex_1().min_w(0).pl(9).truncate().child(this.status || ""))
        .when(canCopyImage(),el=>el.child(copy))
        .child(button("close-image","Close",close).tooltip("Close (Esc)")))
      .child(h_flex().id("image-stage").w_full().min_h(0).flex_1().overflow_hidden()
        .items_center().justify_center().on_size_change((s,cx)=>{
          if (s.width!==this.size.width || s.height!==this.size.height) {
            this.size=s; cx.notify();
          }
        }).on_click(close)
        .when(!!this.pic,el=>el.child(image("private-room/previews/"+this.pic.file)
          .w(size.w).h(size.h).flex_none())));
  }
}

function clock(n) {
  const s = Math.max(0, Math.floor(n || 0));
  return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
}

// Use the sender's peaks when present. Missing waveform data gets a level
// dotted track so we never need to fetch audio just to draw the timeline.
export function trackHeights(samples, width) {
  const count = Math.max(1, Math.min(64, Math.floor(width / 5)));
  const n = samples?.length || 0;
  return Array.from({length:count}, (_,i) => {
    if (!n) return 5;
    const start = Math.floor(i*n/count);
    const end = Math.max(start+1,Math.floor((i+1)*n/count));
    let peak = 0;
    for (let j=start; j<end; ++j) peak = Math.max(peak,samples[j]);
    return 4 + Math.round(28 * Math.min(1,peak/1024));
  });
}

export function trackSeek(e) {
  const x = e.local_position?.x, w = e.bounds?.width;
  if (!Number.isFinite(x) || !(w>0)) return null;
  return "seek:" + Math.round(Math.min(1,Math.max(0,x/w))*1000);
}

export function fileLabel(asset) {
  const type = /\.pdf$/i.test(asset.name) ? "PDF" : "File";
  const size = asset.bytes;
  if (!size) return type;
  const amount = size < 1024 ? size + " B" : size < 1048576 ?
    Math.ceil(size / 1024) + " KiB" : (size / 1048576).toFixed(1) + " MiB";
  return type + "  ·  " + amount;
}

// Leave room for the controls, caption and timestamp in a short window.
// A GPUI scroll handle can only reveal the top of an oversized row.
export function videoWidth(width, height, ratio, expanded) {
  const available = Math.max(80, (height || 800) - 155);
  const limit = Math.min(available, expanded ? 650 : 340);
  return Math.floor(Math.min(width, limit / ratio));
}

function picture(pic, width, limit = 330) {
  const scale = Math.min(width / pic.w, limit / pic.h, 1);
  return image("private-room/previews/" + pic.file)
    .w(Math.floor(pic.w * scale)).h(Math.floor(pic.h * scale)).rounded(9);
}

export function callPictures(frames, paneWidth, t) {
  if (!frames) return null;
  const {remote, local} = frames;
  const width = Math.max(72, (paneWidth || 360) - 32);
  const small = Math.min(144, Math.floor(width / 4));
  const tile = (pic, maxWidth, maxHeight, label) => {
    const scale = Math.min(maxWidth / pic.width, maxHeight / pic.height, 1);
    return div().tooltip(label).child(image("private-room/" + pic.file)
      .w(Math.max(1, Math.round(pic.width * scale)))
      .h(Math.max(1, Math.round(pic.height * scale))).rounded(8));
  };
  return h_flex().w_full().min_w(0).flex_none().py(8).gap(8).bg(t.raised)
    .justify_center().items_center().overflow_hidden()
    .when(!!remote, row => row.child(tile(remote, local ? width-small-8 : width, 288, "Incoming video")))
    .when(!!local, row => row.child(tile(local, remote ? small : width, 112, "Your camera")));
}

// Tokens refer only to media discovered by the reader in this room.
// Pause polling when a panel goes away. The worker also expires idle players.
export class Media {
  constructor(call, resized, showPicture) {
    this.showPicture=showPicture;
    this.resized = resized;
    this.call = call;
    this.states = new Map();
    this.active = null;
  }
  reconcile(items,cx) {
    const assets = items.map(i => i.asset).filter(Boolean);
    const visible = new Set(assets.map(a => a.id));
    for (const key of this.states.keys()) if (!visible.has(key)) this.states.delete(key);
    if (this.active && !visible.has(this.active)) this.stop(cx);
    if (!visible.has(this.fetching)) this.fetching = null;
    this.items = items;
    this.visibleRows = null;
    this.queue = [];
  }
  // Only resolve assets around the viewport, including when scrolling back
  // through a room whose earlier messages have not been rendered yet.
  visible(rows,cx) {
    if (!rows || !this.items || rows === this.visibleRows) return;
    this.visibleRows = rows;
    this.queue = this.items.filter(i => rows.has(i.event) && i.asset?.auto &&
      !this.states.has(i.asset.id)).map(i => i.asset).reverse();
    this.next(cx);
  }
  next(cx) {
    if (this.fetching || !this.queue?.length) return;
    const a = this.queue.shift();
    if (this.states.has(a.id)) return this.next(cx);
    this.start(a,cx);
  }
  start(a,cx,seek) {
    const clip = ["audio","video"].includes(a.kind);
    if (clip) {
      if (this.active) this.stop(cx);
      this.active = a.id;
      this.video = a.kind === "video";
      this.lastPing = 0;
    }
    const prior = this.states.get(a.id);
    const state = {loading:true, saved:prior?.saved,duration:prior?.duration,seek};
    this.states.set(a.id,state);
    if (!clip && a.kind !== "file") this.fetching = a.id;
    this.request(a.id, "load-media", cx);
  }
  playAnimation(a,cx) {
    const prior=this.states.get(a.id);
    if (this.active===a.id || prior?.loading) return;
    if (this.active) this.stop(cx);
    this.active=a.id;
    this.video=true;
    this.lastPing=0;
    this.states.set(a.id,{loading:true,animation:true,frame:prior?.frame,ratio:prior?.ratio});
    this.request(a.id,"play-animation",cx);
    cx.notify();
  }
  downloadAudio(id,cx) {
    if (this.active === id || this.states.get(id)?.pending) return;
    this.states.set(id,{loading:true,duration:this.states.get(id)?.duration});
    this.request(id,"save-audio",cx);
    cx.notify();
  }
  idle(id,state) {
    const {saved,duration} = state || {};
    if (saved || duration) this.states.set(id,{saved,duration});
    else this.states.delete(id);
  }
  stop(cx) {
    const id = this.active;
    this.active = null;
    if (!id) return;
    if (this.states.get(id)?.animation) {
      this.states.delete(id);
      this.visibleRows = null;
    } else this.idle(id,this.states.get(id));
    cx.spawn(async () => { try { await this.call("stop-media",id); } catch {} });
    cx.notify();
  }
  request(id, action, cx) {
    const state = this.states.get(id);
    if (!state) return;
    if (state.pending) {
      if (action !== "poll-media") {
        state.commands ||= [];
        if (state.commands.length < 6) state.commands.push(action);
      }
      return;
    }
    state.pending = true;
    cx.spawn(async cx => {
      let result;
      try { result = await this.call(action,id); }
      catch (e) { result = {error:e.message}; }
      if (this.states.get(id) !== state) return;
      if (result.saved || result.picture || result.error || (result.frame && !state.frame) ||
          (state.loading && !result.loading && this.active === id) || result.description || result.title)
        this.resized(cx);
      // An explicit download survives a later Play, Stop or playback error.
      if (this.active === id && state.saved) result.saved = state.saved;
      if (state.duration && (result.loading || result.saved || result.error || result.ended))
        result.duration ??= state.duration;
      // Herdr loads a new path asynchronously. Paint the previous image
      // under it while the next frame is decoding.
      if (result.frame && !result.ended && state.frame!==result.frame)
        result.under=state.frame;
      if (state.animation) {
        result.animation=true;
        result.ratio ??= state.ratio;
        result.frame ??= state.frame;
      }
      if (result.ended && !state.animation) this.idle(id,result);
      else this.states.set(id,result);
      if ((result.ended || result.error) && this.active === id) this.active = null;
      if (state.seek && this.active === id) {
        if (result.loading) result.seek = state.seek;
        else if (result.duration > 0) this.request(id,state.seek,cx);
        else result.seekFailed = true;
      } else if (state.commands?.length && this.active === id) {
        result.commands = state.commands;
        this.request(id, result.commands.shift(), cx);
      }
      if (this.active === id && !this.video) {
        if (action === "poll-media" && state.seekFailed) result.seekFailed = true;
        if (!!state.seekFailed !== !!result.seekFailed) { this.resized(cx); cx.notify(); }
      }
      if (this.fetching === id && !result.loading) { this.fetching = null; this.next(cx); }
      if (!result.loading && (!state.paused || !result.paused || result.frame !== state.frame ||
          result.time !== state.time)) cx.notify();
    });
    if (action === "load-media") cx.notify();
  }
  tick(here,cx,rows) {
    if (!here) {
      if (this.active) this.stop(cx);
      return;
    }
    this.visible(rows,cx);
    if (this.active) {
      const state = this.states.get(this.active);
      const delay = state?.paused ? 1500 : state?.loading ? 120 : this.video ? 0 : 300;
      if (state && !state.pending && Date.now() - (this.lastPing || 0) >= delay) {
        this.lastPing = Date.now();
        this.request(this.active, "poll-media", cx);
      }
    }
    for (const [id,s] of this.states) {
      if (s.loading && id !== this.active && !s.pending && Date.now() - (this.lastFetch || 0) >= 140) {
        this.lastFetch = Date.now();
        this.request(id, "poll-media", cx);
        break;
      }
    }
  }
  audio(a,t,w,cxStyle) {
    const {ink=t.foreground,timestamp} = cxStyle;
    const id = a.id, state = this.states.get(id) || {};
    const active = this.active === id;
    const playing = active && !state.paused && !state.loading;
    const duration = state.duration || (active && !state.loading ? 0 : a.audio?.duration || 0);
    const position = state.time || 0;
    const width = Math.min(w,306), size = width < 170 ? 36 : 46;
    const gap = width < 170 ? 8 : 14;
    const track = width-size-gap;
    const color = ink;
    const control = (op,label,click) => h_flex().id("audio-"+op+"-"+id)
      .items_center().justify_center().cursor_pointer().accessibility_label(label)
      .tooltip(label).hover(el=>el.opacity(0.8))
      .on_click((_,cx)=>{cx.stop_propagation();click(cx);});
    const label = state.loading ? (active ? "Cancel playback" : "Downloading…")
      : playing ? "Pause" : active ? "Resume" : "Play audio";
    const main = control("play",label+(a.name ? " · "+a.name : ""),cx=>{
      if (state.loading) { if (active) this.stop(cx); }
      else if (active) this.request(id,"pause",cx);
      else this.start(a,cx);
    }).size(size).rounded(size/2).flex_none().bg(t.selected);
    if (state.loading) main.child(div().text_size(18).text_color(ink).child("…"));
    else if (playing) {
      main.gap(4).children([0,1].map(()=>div().w(5).h(19).rounded(2).bg(color)));
    } else main.child(svg("mods/cerebro-direct/audio-play.svg").size(24).text_color(color));

    const bars = trackHeights(a.audio?.waveform,track);
    const wave = h_flex().id("audio-track-"+id).items_center().justify_between()
      .w(track).h(size);
    if (!state.loading && (!active || duration)) wave.cursor_pointer()
      .accessibility_label(duration ? "Seek audio" : "Play audio")
      .tooltip(duration ? "Seek · "+clock(duration) : "Play audio")
      .on_mouse_down("left",(e,cx)=>{
        cx.stop_propagation();
        const action = trackSeek(e);
        if (!action) return;
        if (!active) this.start(a,cx,action);
        else this.request(id,action,cx);
      });
    const elapsed = duration ? position / duration : 0;
    wave.children(bars.map((h,i)=>div().w(3).h(h).rounded(2).bg(color)
      .opacity((i+0.5)/bars.length <= elapsed ? 1 : 0.46)));

    const meta = h_flex().w(width).min_w(0).gap(6).items_center().flex_wrap().text_size(13);
    const time = active && !state.loading ? clock(position)+(duration ? " / "+clock(duration) : "")
      : duration ? clock(duration) : "Audio";
    meta.child(div().opacity(0.9).child(time));
    if (active && !state.loading) {
      const jump = (op,caption) => control(op,caption+" seconds",cx=>this.request(id,op,cx))
        .h(22).px(3).text_size(12).child(caption);
      meta.child(jump("seek-back","−10")).child(jump("seek-forward","+10"))
        .child(control("stop","Stop",cx=>this.stop(cx)).size(22)
          .child(div().size(10).rounded(2).bg(ink)));
    } else if (!state.loading) {
      const saved = state.saved;
      meta.child(control("save",saved ? "Show in folder · "+saved : "Download",cx=>saved
        ? this.request(id,"open-document",cx) : this.downloadAudio(id,cx)).size(22)
        .child(svg("mods/cerebro-direct/audio-save.svg").size(16).text_color(ink).opacity(0.82)));
    }
    if (timestamp) meta.child(div().flex_1()).child(div().opacity(0.85).child(timestamp));
    const card = v_flex().w(width).min_w(0).gap(5).text_color(ink)
      .child(h_flex().items_center().gap(gap).child(main).child(wave)).child(meta);
    if (state.saved) card.child(div().text_size(12).truncate().tooltip(state.saved)
      .child("Downloads / " + state.saved));
    if (state.error) card.child(div().text_size(12).child(state.error));
    if (active && state.seekFailed) card.child(div().text_size(12)
      .child("Couldn’t seek in this recording."));
    return card;
  }
  frames(s,w,h) {
    const frame=file=>image("private-room/previews/"+file).w(w).h(h).rounded(9);
    return div().relative().w(w).h(h).overflow_hidden().rounded(9)
      .when(!!s.under,el=>el.child(div().absolute().left(0).top(0).child(frame(s.under))))
      .child(div().absolute().left(0).top(0).child(frame(s.frame)));
  }
  animation(a,s,t,w,height) {
    const playing=this.active===a.id;
    const ratio=s.ratio || 9/16;
    const width=videoWidth(w,height,ratio,false);
    const h=Math.max(1,Math.round(width*ratio));
    const label=playing ? "Playing animation" : s.loading ? "Loading preview" :
      s.ended ? "Replay animation" : "Play animation";
    return v_flex().gap(4).min_w(0)
      .child(h_flex().id("animation-"+a.id).relative().w(width).h(h).rounded(9)
        .items_center().justify_center().bg(t.border).tooltip(label).accessibility_label(label)
        .when(!playing && !s.loading,el=>el.cursor_pointer().on_click((_,cx)=>{
          cx.stop_propagation();this.playAnimation(a,cx);
        }))
        .when(!!s.frame,el=>el.child(div().absolute().left(0).top(0)
          .child(this.frames(s,width,h))))
        .when(!playing,el=>el.child(h_flex().size(42).rounded(21).justify_center()
          .items_center().bg("#16181c").opacity(0.82).text_color("#ffffff")
          .child(s.loading ? "…" : svg("mods/cerebro-direct/audio-play.svg").size(20)))))
      .when(!!s.error,el=>el.child(div().text_size(12).child(s.error)));
  }
  render(a,t,width,height,style={}) {
    const s = this.states.get(a.id) || {};
    const expanded = this.large === a.id;
    const w = Math.max(90, Math.min(a.kind === "video" && expanded ? 840 :
      a.kind === "link" ? 510 : 444, width-36));
    if (a.kind === "animation") return this.animation(a,s,t,w,height);
    if (a.kind === "audio") return this.audio(a,t,Math.max(68,Math.min(w,width-32)),style);
    const row = v_flex().max_w(w).min_w(0).gap(5);
    const button = (label,click) => h_flex().id(label+a.id).items_center().justify_center()
      .h(30).px(10).rounded(8).cursor_pointer().text_size(13).font_medium()
      .bg(t.selected).text_color(t.foreground).hover(el => el.opacity(0.8))
      .on_click((e,cx) => { cx.stop_propagation(); click(cx); }).child(label);
    const start = cx => this.start(a,cx);
    if (s.error) row.child(div().text_size(12).child(s.error));
    if (a.kind === "file") {
      const card = v_flex().min_w(0).w(Math.min(330,w)).p(12).gap(6).rounded(10)
        .bg(t.background).border_1().border_color(t.border).text_color(t.foreground)
        .child(div().text_color(t.muted).text_size(12).child(fileLabel(a)))
        .child(div().font_semibold().text_size(14).truncate().tooltip(a.name).child(a.name));
      if (s.loading) card.child(div().text_size(13).child("Downloading…"));
      else if (s.saved) {
        card.child(div().text_size(12).text_color(t.muted).truncate()
          .tooltip(s.saved).child("Downloads / " + s.saved))
          .child(button(s.pdf ? "Open PDF" : "Show in folder", cx =>
            this.request(a.id, "open-document", cx)));
      } else {
        card.child(button("Download", start));
      }
      return row.child(card);
    }
    if (a.kind === "link") {
      const info = {...a.card,...s};
      const card = v_flex().w(w).min_w(0).id("card-"+a.id).gap(8).rounded(10)
        .bg(t.background).text_color(t.foreground).p(11).border_1().border_color(t.border)
        .cursor_pointer().tooltip(a.url).on_click((_,cx) => cx.open_url(a.url));
      // Keep the actual destination visible even when the sender supplied a site name.
      const site = info.site && info.site !== a.site ? a.site + "  ·  " + info.site : a.site;
      card.child(div().text_color(t.muted).text_size(12).font_medium().truncate().child(site));
      const copy = v_flex().min_w(0).gap(5);
      const title = info.title || a.label;
      if (title && title!==a.site) copy.child(div().font_semibold().text_size(15).child(title));
      if (info.description) copy.child(div().text_size(13).text_color(t.muted).child(info.description));
      const pic = info.picture;
      if (pic && (pic.w >= 240 || w < 280))
        card.child(picture(pic,w-24,214)).child(copy);
      else if (pic) card.child(h_flex().w_full().gap(10).child(picture(pic,86,86)).child(copy.flex_1()));
      else card.child(copy);
      if (a.privateImage && !pic && !s.loading)
        card.child(button("Load encrypted image",start));
      if (a.card && a.auto && !pic && !s.loading && s.error)
        card.child(button("Retry image",start));
      if (!a.card && !info.title && !info.description && !pic && !s.loading)
        card.child(button("Load site details",start)
          .tooltip("Share this URL with your Matrix homeserver to load the page details"));
      if (s.loading && !a.card) card.child(div().text_color(t.muted).text_size(12).child("Loading preview…"));
      return row.child(card);
    }
    if (a.kind==="image" && s.picture) {
      return row.child(div().id("pic-"+a.id).cursor_pointer().tooltip("View image")
        .when(canCopyImage(),el=>el.on_mouse_down("right",(_,cx)=>{
          cx.stop_propagation(); this.showPicture(a.id,s.picture,true);
        })).on_click((_,cx)=>{
          cx.stop_propagation(); this.showPicture(a.id,s.picture,false);
        }).child(picture(s.picture,w)));
    }
    const video = a.kind === "video";
    if (video && this.active === a.id) {
      if (s.frame) {
        const ratio = s.ratio || 9/16;
        const width = videoWidth(w,height,ratio,expanded);
        row.child(div().id("frame-"+a.id).cursor_pointer()
          .tooltip(expanded ? "Reduce video" : "Expand video")
          .on_click((_,cx)=>{ this.large=expanded ? null : a.id; this.resized(cx); cx.notify(); })
          .child(this.frames(s,width,Math.round(width*ratio))));
      }
      if (s.duration>0) row.child(div().w(w).h(4).rounded(2).bg(t.input)
        .child(div().h(4).rounded(2).bg(t.accent)
          .w(Math.floor(w*Math.min(1, Math.max(0,s.time/s.duration))))));
      const controls = h_flex().items_center().gap(6).flex_wrap();
      if (!s.loading) controls
        .child(button("−10s",cx => this.request(a.id,"seek-back",cx)))
        .child(button(s.paused ? "▶ Resume" : "Ⅱ Pause",cx => this.request(a.id,"pause",cx)))
        .child(button("+10s",cx => this.request(a.id,"seek-forward",cx)));
      controls.child(button("■ Stop",cx=>this.stop(cx)))
        .child(div().text_size(12).child(s.loading ? "Loading…" :
          clock(s.time) + " / " + clock(s.duration)));
      row.child(controls);
      return row;
    }
    if (s.loading) return row.child("Loading…");
    return row.child(button(video ? "▶ Play video" : "Load image",start));
  }
}
