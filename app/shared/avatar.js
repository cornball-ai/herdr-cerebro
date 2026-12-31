// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later
// Leading emoji and program icon rules adapted from Herdr App 0.1.21 (Apache-2.0).
import { div, svg, image } from "gpui-kit";
import { h_flex } from "gpui-base";

const luminance = hex => {
  const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map(c => c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
// Keep the whole leading emoji in the avatar (same rule in spaces and picker).
// Newer pictographs such as 🖥 may be drawn as emoji without VS16. A trailing
// selector, modifier or joiner can signal that we matched only part of a glyph.
export const EMOJI = /^(?:[#*0-9]\uFE0F?\u20E3|\p{Regional_Indicator}{2}|(?:\p{Emoji_Presentation}|(?=[\u{1F000}-\u{1FFFF}])\p{Extended_Pictographic}|\p{Extended_Pictographic}(?=\uFE0F)|\p{Emoji_Modifier_Base}(?=\p{Emoji_Modifier}))\uFE0F?[\p{Emoji_Modifier}\u{E0020}-\u{E007F}]*(?:\u200D\p{Extended_Pictographic}\uFE0F?\p{Emoji_Modifier}?)*)(?![\p{Grapheme_Extend}\p{Emoji_Modifier}\u200D])/u;

function initials(name) {
  const words = name.trim().split(/\s+/);
  const first = [...words[0]][0] || "?";
  return (first + (words.length > 1 ? [...words.at(-1)][0] : "")).toUpperCase();
}

function thumb(file, size) {
  if (typeof file !== "string" || !/^[a-f0-9]{16}\.png$/.test(file)) return null;
  return image("private-room/avatars/" + file).size(size).rounded_full();
}

// The room header already carries the bridge badge. Identify the author here.
export function senderAvatar(name, file, t, size=32) {
  const photo = typeof file === "string" &&
    /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}\.png$/.test(file) &&
    image("private-room/previews/" + file).size(size).rounded_full();
  return h_flex().size(size).flex_none().rounded_full().items_center().justify_center()
    .bg(t.selected).text_color(t.foreground).text_size(size<24 ? 9 : 12).font_semibold()
    .child(photo || EMOJI.exec(name)?.[0] || initials(name));
}

function programIcon(program, size, t) {
  if (!program?.icon) return null;
  return program.tint ? svg(program.icon).size(size).text_color(t.foreground)
    : image(program.icon).size(size);
}

export function serverMark(info) {
  if (!info || (info.source && info.source !== "Matrix") || info.badge) return null;
  if (info.server === "matrix.org") return "matrix";
  if (info.server === "cornball.ai") return "cornball";
  return null;
}

export function avatar(w, t, fill, size) {
  const picture = thumb(w.room?.photo, size);
  const emoji = EMOJI.exec(w.name)?.[0];
  const face = h_flex().size(size).flex_none().items_center().justify_center().rounded_full()
    .bg(picture ? t.background : fill).text_color(luminance(fill) > 0.18 ? "#1b1b1b" : "#ffffff")
    .text_size(emoji ? 16 : 11.5).font_semibold()
    .child(picture || emoji || initials(w.name));
  const source = w.room?.source || (w.room ? "Matrix" : null);
  const icon = w.room ? thumb(w.room.badge, 13) : programIcon(w.program, 12, t);
  const label = source || w.program?.name;
  const slot = div().size(size+4).flex_none().relative().child(div().absolute().right(0).bottom(0).child(face));
  if (!icon && !label) return slot;
  const server = serverMark(w.room);
  const whatsapp = !icon && source === "WhatsApp";
  const mark = whatsapp ? svg("mods/cerebro-views/call.svg").size(11).text_color("#ffffff")
    : server === "matrix" ? svg("mods/cerebro-views/matrix-icon.svg").size(11).text_color("#000000")
    : server === "cornball" ? image("mods/cerebro-views/server_cornball.png").size(16).rounded_full()
    : icon || (label === "Bot" ? svg("icons/agent.svg").size(11).text_color(t.foreground)
    : label === "Matrix" ? "[m]" : [...label][0].toUpperCase());
  return slot.child(h_flex().absolute().left(0).top(0).size(server ? 18 : 16).rounded_full()
    .items_center().justify_center().bg(whatsapp ? "#128c50" : server === "matrix" ? "#ffffff" : t.background).border_1().border_color(t.border)
    .text_size(label === "Matrix" ? 8 : 10).font_bold().text_color(t.foreground).child(mark));
}
