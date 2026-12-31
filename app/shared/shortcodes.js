// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Same data and UTF-16 cursor semantics as the native Matrix picker.
import { names } from "./names.js";

const exact = new Map();
for (const [glyph, codes] of names) {
  if (codes) for (const code of codes.split(" ")) exact.set(code, glyph);
}

// Only the token immediately before a collapsed selection can be changed.
// In particular, don't interpret a URL, a time, or a code span as a request.
export function shortcodeAt(text, {start, end}) {
  if (start !== end || !end || end > text.length) return null;
  const match = /:([A-Za-z0-9_+-]{2,64})(:?)$/.exec(text.slice(Math.max(0, end-66), end));
  if (!match) return null;
  const from = end - match[0].length;
  if (from && !/[\s([{]/.test(text[from-1])) return null;
  if (text.includes("\x60")) {
    const prefix = text.slice(0, from);
    if (prefix.split("\x60\x60\x60").length % 2 === 0 ||
        prefix.slice(prefix.lastIndexOf("\n")+1).split("\x60").length % 2 === 0) return null;
  }
  const code = match[1].toLowerCase();
  if (!match[2] && /[A-Za-z0-9_+:-]/.test(text[end] || "")) return null;
  if (match[2] && !exact.has(code)) return null;
  return {start:from, end, code, glyph:match[2] ? exact.get(code) : null};
}

export function searchEmoji(value) {
  const query = value.trim().toLowerCase().replace(/^:|:$/g, "");
  if (!query || query.length > 80) return [];
  const terms = query.replace(/_/g, " ").split(/\s+/).filter(Boolean);
  if (!terms.length || terms.length > 8) return [];
  const groups = [[], [], [], []];
  const direct = exact.get(query);
  for (const [glyph, codes, words] of names) {
    if (glyph !== query && glyph !== direct && !terms.every(term => words.includes(term))) continue;
    const rank = glyph === direct || glyph === query ? 0 :
      codes.startsWith(query) || codes.includes(" " + query) ? 1 :
      words.startsWith(terms[0]) || words.includes(" " + terms[0]) ? 2 : 3;
    groups[rank].push({glyph, label:codes ? ":" + codes.split(" ")[0] + ":" : words.trim()});
  }
  return groups.flat();
}

// Recheck the selection on activation. A cursor move needn't emit a change event.
export function insertEmoji(input, glyph, token) {
  if (token) {
    const live = shortcodeAt(input.value(), input.selected_range());
    if (!live || live.start !== token.start || live.end !== token.end || live.code !== token.code)
      return false;
    input.set_selected_range({start:live.start, end:live.end});
  }
  input.replace(glyph);
  return true;
}
