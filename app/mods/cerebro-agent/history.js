// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Keep a verified conversation visible during transient observer failures.
// Never keep the old composer attached after a session or terminal change.
export function readFailure(chat, error, current, paging) {
  if (error.setup && current && chat.pin?.machine && !chat.dock && !paging && !chat.rows?.length) {
    chat.setup = {pin:chat.pin, busy:false};
    return;
  }
  if (!current || error.threadChanged || !chat.session) {
    chat.reset();
    chat.error = error.message;
  } else if (paging) {
    chat.view.intent = false;
    chat.pageError = (error.message || "History unavailable.") + " Scroll again to retry.";
  } else {
    chat.error = error.message || "Refresh failed. Retrying…";
  }
}

// Opening a tab and retrying a read never provision a remote machine.
// Only the labelled install button calls this function.
export async function installOnHost(chat, offer, helper, cx) {
  if (!offer || chat.setup !== offer || offer.busy) return;
  const {pin} = offer;
  if (!pin.machine || !chat.sameThread(pin)) {
    offer.message = "The terminal changed. Select the agent again.";
    cx.notify();
    return;
  }
  offer.busy = true;
  cx.notify();
  try {
    const result = await helper(["--install-agent", pin.machine], 45000);
    if (!result?.ready) throw Error("Check the host tools before retrying.");
    if (chat.setup === offer) {
      chat.setup = null;
      if (chat.sameThread(pin)) chat.read(cx);
    }
  } catch (e) {
    offer.message = e.message || "Could not confirm installation. Check the host tools.";
  } finally {
    offer.busy = false;
    cx.notify();
  }
}

// A page ends at a complete journal record. New appends have no effect on
// the boundaries used for the trip back down. Keep only three pages in RAM.
export class AgentHistory {
  constructor() {
    this.pages = [];
    this.returnTo = [];
  }
  get more() { return this.pages[0]?.before; }
  get newer() { return this.returnTo.at(-1); }
  get full() { return this.pages.length >= 3; }
  get end() { return this.returnTo[0] || this.pages.at(-1)?.end; }
  apply(page, direction) {
    if (direction === 1) {
      if (!this.more || page.end !== this.more) throw Error("Earlier messages changed.");
      if (this.full) this.returnTo.push(this.pages.pop().end);
      this.pages.unshift(page);
    } else if (direction === -1) {
      if (!this.newer || page.end !== this.newer || page.before !== this.pages.at(-1).end)
        throw Error("Later messages changed.");
      this.returnTo.pop();
      this.pages.shift();
      this.pages.push(page);
    } else {
      this.pages = [page];
      this.returnTo = [];
    }
    // A tool's result can occur after the page containing its invocation.
    const calls = new Map(), rows = [];
    for (const part of this.pages) {
      for (const [id,status] of part.completions || []) {
        const call = calls.get(id);
        if (call) call.status = status;
      }
      for (const row of part.rows) {
        if (row.callId) calls.set(row.callId,row);
        rows.push(row);
      }
    }
    return rows;
  }
}
