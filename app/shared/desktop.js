// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { appHome, window } from "herdr";

// Gallery activation, the sidebar and the pane must use the same binary.
// Standalone Agent Chat has a reader in its own mod directory instead.
export function helperPath(standalone=false, platform=window()?.platform, home=appHome()) {
  const name=standalone ? "/mods/cerebro-agent/reader" : "/private-room/helper";
  return home + name + (platform==="windows" ? ".exe" : "");
}

export function imageClipboard(platform=window()?.platform) {
  return platform==="linux";
}

// appHome() preserves the caller's spelling. The helper compares the
// actual directories again after rejecting junctions and resolving aliases.
export function sameProfile(saved, home, platform=window()?.platform) {
  if (typeof saved!=="string" || !saved || typeof home!=="string") return false;
  if (platform!=="windows") return saved===home;
  const path = value => value.replaceAll("\\","/").replace(/\/+$/, "").toLowerCase();
  return path(saved)===path(home);
}
