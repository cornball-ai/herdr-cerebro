// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Codex 0.178 pending_input_preview.rs. These are display hints only.
// Never copy them into history, the Matrix mirror, or the send path.
const headings = [
  "Messages to be submitted after next tool call",
  "Messages to be submitted at end of turn",
  "Queued follow-up inputs"
];

export function pendingInputs(lines, session) {
  const status = lines.slice(-3).filter(line =>
    /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\s*·/i.test(line.trim()));
  if (status.length !== 1 || status[0].split("·")[0].trim() !== session) return [];
  // Work backwards from the live composer. A prior turn in scrollback or a
  // draft below the prompt must never appear as another queued message.
  const prompt = lines.findLastIndex(line => /^\s*›(?:\s|$)/.test(line));
  if (prompt < 1) return [];
  const sections = [];
  let current, indent, header;
  for (const raw of lines.slice(0, prompt)) {
    const line = raw.trimEnd();
    if (!line.trim()) continue;
    const title = /^(\s*)• (Messages to be submitted\b.*|Queued follow-up inputs)$/.exec(line);
    if (title) {
      indent = title[1];
      header = title[2];
      current = null;
      continue;
    }
    const body = line.startsWith(indent) ? line.slice(indent.length) : "";
    if (header && /^  ↳ /.test(body)) {
      const label = headings.find(name => header === name ||
        (name === headings[0] && header.startsWith(name + " (press ")));
      if (!label) return [];
      current = {label, messages:[]};
      sections.push(current);
      header = "";
    }
    if (header && /^  \S/.test(body)) {
      header += " " + body.trim();
    } else if (current && /^  ↳ /.test(body)) {
      current.messages.push(body.slice(4));
    } else if (current && /^    \S/.test(body)) {
      if (!body.endsWith(" edit last queued message"))
        current.messages[current.messages.length-1] += "\n" + body.slice(4);
    } else {
      current = null;
      header = "";
      sections.length = 0;
    }
  }
  return current ? sections : [];
}
