// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// The layout controller and each view must agree about the focused pane.
// Focus resolution and mode map adapted from satoramoto-labs/herdr-mods
// b0f11fb43fa6fa59dc202f81ce1d55a4b00775db, pane-composer/composer-mode.js.
/*
MIT License

Copyright (c) 2026 Ryan Gavin

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/
import { focused, terminals, agents, layout, terminalRows, exec, window } from "herdr";
import { helperPath } from "./desktop.js";

// Herdr Core may return a Windows executable name for a local terminal.
export function providerName(name) {
  return typeof name === "string" && /^(claude|claude-code|codex)\.exe$/i.test(name)
    ? name.slice(0,-4).toLowerCase() : name;
}

export function withMode(map, key, mode) {
  const next = { ...map };
  if (mode !== "main") next[key] = mode;
  else delete next[key];
  return next;
}

export function selected() {
  const f = focused();
  // A temporary terminal.show replacement is not an attached agent pane.
  if (!f?.pane || f.shown || !f.terminal) return null;
  const address = f.terminal;
  const term = terminals().find(t => t.address === address && t.state === "live");
  if (!term) return null;
  const a = agents().find(a => a.address === address && a.pane === f.pane);
  const app = providerName(term.report?.app || term.foreground?.name || a?.app || a?.program?.key);
  if (!["claude", "claude-code", "codex"].includes(app)) return null;
  const key = JSON.stringify([f.space, f.tab, f.pane, address, term.created_ms,
    term.pid, term.foreground?.pid, app]);
  return { ...a, key, address, pane: f.pane, tab: f.tab, space: f.space, app };
}

function find(node, id) {
  if (!node || node.id === id) return node;
  for (const child of node.children || []) {
    const match = find(child, id);
    if (match) return match;
  }
}

export function showing() {
  return find(layout(), "cerebro-surface")?.active || "main";
}

export function target(address) {
  const t = terminals().find(item => item.address === address);
  if (!t || t.state !== "live") return null;
  const provider = providerName(t.report?.app || t.foreground?.name);
  const base = { address, machine: address.includes("/") ? address.split("/")[0] : "",
    created: t.created_ms, pid: t.pid, foreground: t.foreground?.pid };
  if (provider === "claude" || provider === "claude-code") {
    const pid = t.foreground?.pid || t.pid;
    return pid ? { ...base, provider: "claude", source: String(pid) } : null;
  }
  if (provider !== "codex") return null;
  const total = terminalRows(address, 0, 0)?.total;
  if (!total) return null;
  const ids = terminalRows(address, Math.max(0, total - 3), 3)?.rows
    .map(row => row.cells.map(c => c.text || " ").join("").trim()
      .match(/^([a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12})\s*·\s*\S/i)?.[1])
    .filter(Boolean);
  return ids?.length === 1 ? { ...base, provider: "codex", source: ids[0] } : null;
}

let standalone = true;
export function useGalleryHelper() {
  standalone = false;
}

export async function helper(args, timeout = 12000) {
  const r = await exec(helperPath(standalone), args, {timeout});
  if (r.code !== 0) throw Error("The agent helper stopped. Reopen this thread.");
  const result = JSON.parse(r.stdout);
  if (result.error) {
    const error = Error(result.error);
    error.threadChanged = !!result.threadChanged;
    error.setup = result.setup === true;
    error.refused = !!result.refused;
    throw error;
  }
  return result;
}

export function sameTarget(pin) {
  return !!pin && JSON.stringify(target(pin.address)) === pin.identity;
}

export async function thread(pin, session) {
  return helper(["--thread", pin.machine, pin.provider, pin.source, session]);
}

export function canReply(platform=window()?.platform) {
  return !standalone || platform !== "windows";
}

export function hasDock() {
  return canReply() && !!find(layout(), "cerebro-compose");
}
