// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { appHome, closeOverlay, exec, focused, notify, panes, run, terminals } from "herdr";

export async function helper(args, timeout = 12000) {
  const r = await exec(appHome() + "/mods/replide/helper", args, {timeout});
  if (r.code !== 0) throw Error("Could not run the replide helper.");
  const result = JSON.parse(r.stdout);
  if (result.error) {
    const error = Error(result.error);
    error.refused = !!result.refused;
    throw error;
  }
  return result;
}

function consoleTarget() {
  const f = focused();
  if (!f?.terminal || !f.pane || f.shown) return null;
  const term = terminals().find(t => t.address === f.terminal);
  if (term?.state !== "live" || term.status || !term.foreground?.pid || !term.foreground.name ||
      !term.pid || !term.created_ms || /^(codex|claude|claude-code)$/i.test(term.foreground.name)) {
    return null;
  }
  return {pane:f.pane, tab:f.tab, address:f.terminal, created:term.created_ms, pid:term.pid,
    foreground:term.foreground.pid, program:term.foreground.name};
}

export function openScript(cx, overlay) {
  const pin = consoleTarget();
  const existing = panes().find(p => p.tab === focused()?.tab && p.mod === "replide");
  if (existing || !pin) {
    closeOverlay(overlay);
    if (existing?.focused) {
      run("replide.focus");
    } else if (existing) {
      notify({title:"This tab already has a script. Select it above its console or close it first."});
    } else {
      notify({title:"Select a running R console or terminal first."});
    }
    return;
  }
  run("pane.split", {pane:pin.pane, direction:"down", mod:"replide", props:{pin}});
  // Wait for the split to exist. Closing the overlay cancels its timers.
  cx.timer.after(35, () => {
    const added = panes().find(p => p.tab === pin.tab && p.mod === "replide");
    if (added && panes().some(p => p.pane === pin.pane && p.terminal === pin.address)) {
      run("pane.swap", {pane:pin.pane, target:added.pane});
      run("pane.rename", {pane:added.pane, name:"Script · " + pin.address});
    } else {
      notify({title:"Could not open a script above this terminal."});
    }
    closeOverlay(overlay);
  });
}
