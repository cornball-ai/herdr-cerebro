// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Codex can prefix the thread name with an ID and a live activity glyph.
// Preserve plain titles and IDs inside the thread name. Never rename the terminal.
export function readableTitle(lead) {
  const title = (lead?.title || "").trim();
  if ((lead?.program?.key || lead?.program?.name || lead?.app || "").toLowerCase() !== "codex")
    return title;
  const id = /^[\s|\u2800-\u28ff]*[\da-f]{8}-(?:[\da-f]{4}-){3}(?:[\da-f]{12}|[\da-f]{1,11}(?:\.{3}|…))(?=$|[\s|])/i;
  if (!id.test(title)) return title;
  const rest = title.replace(id,"").replace(/^[\s|\u2800-\u28ff…]+/u,"");
  const last = rest.lastIndexOf(" | ");
  return (last > 0 ? rest.slice(0,last) : rest).trim();
}

export function conversationTitle(tab, agent, pane) {
  const program = pane?.program || agent.program || {name:agent.app};
  const name = tab?.named ? tab.name : agent.tab_name;
  if (name && name !== program.name && (tab?.named || !/^\d+$/.test(name))) return name;
  const live = readableTitle({...agent, title:pane?.title || agent.title, program});
  if (live && !/^[~/]|^[A-Za-z]:\\/.test(live) && !live.includes("@") &&
      live !== agent.address && live.toLowerCase() !== program.key) return live;
  return agent.pane_name || program.name || agent.app || "Agent";
}
