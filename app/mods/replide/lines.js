// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Track R quotes across lines. A line beginning with # inside a string
// is data. Skip to the next delimiter natively, even in a large file.
function quoteAfter(text, quote = "") {
  const tokens = /[\\#'"\x60]/g;
  let match;
  while ((match = tokens.exec(text))) {
    const token = match[0];
    if (token === "\\") tokens.lastIndex++;
    else if (quote) { if (quote === token) quote = ""; }
    else if (token === "#") {
      const end = text.indexOf("\n", tokens.lastIndex);
      if (end < 0) break;
      tokens.lastIndex = end + 1;
    } else quote = token;
  }
  return quote;
}

function selectedCode(source, from, text) {
  if (!/^\s*#/m.test(text)) return text;
  let quote = quoteAfter(source.slice(0, from));
  return text.split("\n").filter(line => {
    if (!quote && /^\s*#/.test(line)) return false;
    quote = quoteAfter(line, quote);
    return true;
  }).join("\n");
}

// Herdr's editor and JS string offsets both count UTF-16 code units.
export function submission(source, {start, end}, program = "R") {
  const from = Math.min(start, end);
  const to = Math.max(start, end);
  const r = /^(?:R|radian|Rscript)$/i.test(program);
  if (from !== to) {
    const selected = source.slice(from, to).replace(/\r\n/g, "\n");
    const text = r ? selectedCode(source, from, selected) : selected;
    return {text:text.replace(/\n+$/, "")};
  }
  // Scan the prefix only when the current or following line looks like
  // a comment. Skipped comments and empty lines leave quote state alone.
  let quoted;
  const skip = (line, at) => {
    if (!line.trim()) return true;
    if (!r || !/^\s*#/.test(line)) return false;
    quoted ??= !!quoteAfter(source.slice(0, at));
    return !quoted;
  };
  const left = from ? source.lastIndexOf("\n", from - 1) + 1 : 0;
  const right = source.indexOf("\n", from);
  const line = source.slice(left, right < 0 ? source.length : right).replace(/\r$/, "");
  const text = skip(line, left) ? "" : line;
  // A line of string data can also close the quote before the next comment.
  if (text) quoted = undefined;
  // Only run the current line. Move over comments without executing the
  // next statement until the user presses Ctrl+Enter again.
  let next = right < 0 ? source.length : right + 1;
  while (next < source.length) {
    const end = source.indexOf("\n", next);
    if (!skip(source.slice(next, end < 0 ? source.length : end), next)) break;
    next = end < 0 ? source.length : end + 1;
  }
  return {text, next, append: right < 0 && !!text};
}
