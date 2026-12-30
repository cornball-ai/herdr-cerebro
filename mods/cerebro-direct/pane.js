// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Herdr supplies pane IDs to headers, but a body can receive only its
// original props. Resolve the room on first display and keep that identity.
export function chatPane(focus, spaces, panes, id, place) {
  if (!focus?.tab || !spaces.some(s => s.active && s.machine === null && s.id === focus.space))
    return null;
  if (place && (focus.space !== place[0] || focus.tab !== place[1])) return null;
  let match;
  for (const p of panes) {
    if (p.tab !== focus.tab) continue;
    if (p.zoomed && p.mod !== "cerebro-direct") return null;
    if (p.mod !== "cerebro-direct" || (id && p.pane !== id)) continue;
    if (match) return null;
    match = p;
  }
  return match || null;
}

// A picker may ask only the pane it was opened over to focus its Find box.
// Shared state contains no search text or Matrix identity.
export function findRequested(request, place, pane, now) {
  return !!request && !!place && !!pane && request.space === place[0] &&
    request.tab === place[1] && request.pane === pane &&
    now >= request.at && now - request.at < 1500;
}

// Sampled by the existing 180 ms viewport timer. A quick tab visit can
// finish before the first room poll. Wait for two visible samples of the
// same revision, then leave retries to normal polling.
export class ReadMarker {
  due(rev) {
    const ready=!!rev && rev===this.previous && rev!==this.sent;
    this.previous=rev;
    if (ready) this.sent=rev;
    return ready;
  }
}

export function callTools(data,busy) {
  const call=!!(data.key && data.encrypted && !data.offline && !busy &&
    ["start","join"].includes(data.call?.phase));
  return {call,camera:call && !!data.call.canShareCamera};
}

// The header can request confirmation. Only the pane's local button can dial.
export function confirmation(d,dial,busy,width) {
  if (!dial || dial.key!==d.key || dial.phase!==d.call?.phase ||
      !callTools(d,busy)[dial.video?"camera":"call"]) return null;
  const label=dial.phase==="join" ? "Join call" : d.peer ? "Call" : "Call everyone";
  // Right of Phone are the two split icons and More. Leave room for Cancel.
  const center=dial.video ? 155 : 121;
  const half=label==="Call" ? 26 : label==="Join call" ? 38 : 55;
  return {label,pad:Math.max(8,Math.min(center-half,(width||0)-2*half-105))};
}

export function liveCaptions(d) {
  const c=d.call;
  return d.key && d.peer && d.encrypted && !d.offline && c?.phase==="here" &&
    c.session && c.captions?.length ? c : null;
}

function ticket(data) {
  if (data?.key && data.encrypted && !data.offline && data.call?.phase === "here")
    return data.call.preview;
}

function picture(pic) {
  if (!pic || !/^call-[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}\.jpg$/.test(pic.file))
    return null;
  return [pic.width, pic.height].every(n => Number.isInteger(n) && n > 0 && n <= 512)
    ? pic : null;
}

// A hidden pane may have an outstanding helper request. Invalidate its
// result even if the user returns to the same call before it completes.
export class CallPreview {
  frames(data) {
    const s = this.session;
    return s && s.key === data?.key && s.id === ticket(data) ? s.frames : null;
  }
  tick(data, cx, read) {
    const id = ticket(data);
    if (this.session && (!id || this.session.id !== id || this.session.key !== data.key)) {
      const redraw = this.session.frames;
      this.session = null;
      if (redraw) cx.notify();
    }
    if (!id) return;
    const s = this.session ||= { key:data.key, id };
    if (s.busy) return;
    s.busy = true;
    cx.spawn(async cx => {
      let next;
      try { next = (await read(id))?.pictures; } catch {}
      s.busy = false;
      if (s !== this.session) return;
      const remote = picture(next?.remote);
      const local = picture(next?.local);
      if (remote?.file === s.frames?.remote?.file && local?.file === s.frames?.local?.file) return;
      s.frames = remote || local ? { remote, local } : null;
      cx.notify();
    });
  }
}
