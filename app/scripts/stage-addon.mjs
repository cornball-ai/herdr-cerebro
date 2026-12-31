// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Local developer builds only. No release archives or changes to Herdr.
import { constants, copyFileSync, mkdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

export function stageAddon(build, dest) {
  const suffix = process.platform === "win32" ? ".exe" : "";
  const names = ["chat-observer","chat-branch","cerebro"];
  for (const name of names) {
    const source = join(build,name + suffix);
    if (!statSync(source).isFile()) throw Error("Missing executable: " + source);
  }
  mkdirSync(dest, {mode:0o700});
  const bin = join(dest, "bin");
  mkdirSync(bin, {mode:0o700});
  for (const name of names) {
    const file = name + suffix;
    const target = join(name === "cerebro" ? dest : bin, file);
    copyFileSync(join(build,file),target,constants.COPYFILE_EXCL);
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  if (process.argv.length !== 4) throw Error("Usage: node stage-addon.mjs BUILD NEW_DIRECTORY");
  if (!["darwin","win32"].includes(process.platform)) {
    throw Error("On Linux use app/scripts/package-linux.sh.");
  }
  stageAddon(resolve(process.argv[2]),resolve(process.argv[3]));
}
