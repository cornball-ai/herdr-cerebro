// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Developer test profile only. Release packaging also collects licenses
// and checks the binary inventory for the target OS.
import { constants, copyFileSync, mkdirSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const app = fileURLToPath(new URL("../", import.meta.url));

export function stageAgent(build, root, target = process.platform) {
  if (!["darwin", "linux", "win32"].includes(target)) throw Error("Unknown target");
  const mkdir = path => mkdirSync(path, {mode:0o700});
  const copy = (src, dest) => copyFileSync(src, dest, constants.COPYFILE_EXCL);
  mkdir(root); // Never merge into an existing Herdr profile.
  mkdir(join(root, "layouts"));
  mkdir(join(root, "mods"));
  for (const mod of ["cerebro-agent", "cerebro-views"]) mkdir(join(root, "mods", mod));
  for (const name of ["layouts/cerebro-agent.json", "keys.json"]) {
    copy(join(app, "standalone", name), join(root, name));
  }
  const files = readFileSync(join(app, "standalone", "agent-files.txt"), "utf8");
  for (const line of files.split(/\r?\n/)) {
    if (!line || line.startsWith("#")) continue;
    const [mod, file] = line.split(" ");
    if (!["cerebro-agent", "cerebro-views"].includes(mod)) throw Error("Unknown mod");
    copy(join(app, file), join(root, "mods", mod, basename(file)));
  }
  const suffix = target === "win32" ? ".exe" : "";
  const tool = (from, name = from) => {
    const dest = join(root, "mods", "cerebro-agent", name + suffix);
    copy(join(build, from + suffix), dest);
    return dest;
  };
  return {
    reader:tool("cerebro-agent-reader", "reader"),
    observer:tool("chat-observer"),
    branch:tool("chat-branch")
  };
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  if (process.argv.length < 4 || process.argv.length > 5) {
    throw Error("Usage: node stage-agent.mjs BUILD NEW_PROFILE [darwin|linux|win32]");
  }
  stageAgent(resolve(process.argv[2]), resolve(process.argv[3]), process.argv[4]);
}
