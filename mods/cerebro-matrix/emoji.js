// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { div, image } from "gpui-kit";
import { glyphs } from "./glyphs.js";

// The Linux text stack can prefer monochrome symbols over the color font.
// Use local glyphs for reactions, the picker and standalone emoji.
const lookup = new Map();
for (let i = 0; i < glyphs.length; i++) {
  const glyph = glyphs[i];
  if (glyph) lookup.set(glyph.replace(/\uFE0F/g, ""), i);
}

const cluster = /[#*0-9]\uFE0F?\u20E3|\p{Regional_Indicator}{2}|(?:\p{Extended_Pictographic}|\p{Emoji_Presentation})[\uFE0E\uFE0F]?[\p{Emoji_Modifier}\u{E0020}-\u{E007F}]*(?:\u200D\p{Extended_Pictographic}\uFE0F?\p{Emoji_Modifier}?)*(?![\p{Grapheme_Extend}\p{Emoji_Modifier}\u200D])/gu;

export function glyphIndex(text) {
  return lookup.get(text.replace(/\uFE0F/g, ""));
}

export function symbol(text, size) {
  const i = glyphIndex(text);
  if (i === undefined) return div().text_size(size).child(text);
  // Each image is 32 columns of 32 glyphs, in column-major order.
  const page = i >> 10, col = (i >> 5) & 31, row = i & 31;
  return div().size(size).relative().flex_none().overflow_hidden()
    .accessibility_label(text)
    .child(image("mods/cerebro-views/emoji-" + page + ".png")
      .absolute().size(32 * size).left(-col * size).top(-row * size));
}

// Retain complete sequences and all unknown text. Respect explicit text
// presentation, and leave ordinary punctuation in the surrounding font.
export function splitEmoji(text) {
  const runs = [];
  let offset = 0, count = 0;
  for (const match of text.matchAll(cluster)) {
    const glyph = match[0];
    if (glyph.includes("\uFE0E") || glyphIndex(glyph) === undefined ||
        (!/[\p{Emoji_Presentation}\uFE0F\u20E3\p{Emoji_Modifier}]/u.test(glyph)
          && !/[❤☀☕✔☺✈✌☹⚠]/u.test(glyph))) continue;
    if (++count > 80) return null;
    if (match.index > offset) runs.push({text:text.slice(offset, match.index)});
    runs.push({glyph});
    offset = match.index + glyph.length;
  }
  if (!count) return null;
  if (offset < text.length) runs.push({text:text.slice(offset)});
  return runs;
}
