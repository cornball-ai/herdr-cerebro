// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Only generated Gallery copies use this entry point. The managed launcher
// and the standalone Agent Chat mod still load the original view directly.
import Surface from "./surface.js";
import { helperPath, sameProfile } from "./desktop.js";
import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { appHome, checking, exec, props, readTextFile, run, theme } from "herdr";

async function installed(version) {
  const home = appHome();
  const base = home + "/private-room/";
  try {
    const text = await readTextFile(base + "gallery.json");
    if (!text) return false;
    const receipt = JSON.parse(text);
    if (receipt.version !== version || !sameProfile(receipt.home,home)) return false;
    const result = await exec(helperPath(), ["--gallery-check", version, home],
      { timeout: 4000 });
    if (result.stdout.trim() === "package-missing") return "moved";
    return result.code === 0 && result.stdout.trim() === version;
  } catch (_) { return false; }
}

// The exporter supplies the release number from the same Rust build.
export default class Gallery extends Surface {
  init(args, cx) {
    if (checking()) {
      this.ready = true;
      return super.init(args, cx);
    }
    this.ready = null;
    cx.spawn(async cx => {
      const status = await installed(release);
      this.moved = status === "moved";
      this.ready = status === true;
      if (this.ready) super.init(args, cx);
      cx.notify();
    });
  }
  render(cx) {
    if (this.ready) return super.render(cx);
    if (this.ready === null || props()?.foot || props()?.agents || props()?.dock ||
        props()?.recent || props()?.surface) return div();
    const t = theme();
    if (props()?.matrix) {
      return h_flex().items_center().px(12).gap(12).size_full().text_color(t.foreground)
        .child(this.moved ? "Cerebro can’t find its package." :
          "Install the matching tools for Matrix and Agent Chat.")
        .child(h_flex().id("cerebro-setup").items_center().px(10).h(28).rounded(6)
          .cursor_pointer().bg(t.raised).hover(s => s.bg(t.hover))
          .on_click(() => run("mod.open", {name:"cerebro-matrix"}))
          .child("Show setup"));
    }
    return v_flex().p(24).gap(12).text_color(t.foreground)
      .child(div().font_medium().text_size(18).child(this.moved ?
        "The Cerebro package moved or is incomplete" : "Set up Cerebro"))
      .child("Run this command from the complete herdr-cerebro package (" + release + ").")
      .child("Other mods in this profile can also use the helper for Matrix and Agent Chat.")
      .child(div().bg(t.raised).rounded(6).p(10).child("./cerebro --install-herdr"))
      .child("For a custom profile, add --home followed by its path. Then restart Herdr.");
  }
}

const release = "0.0.1-dev84";
import { useGalleryHelper } from './modes.js';
useGalleryHelper();
