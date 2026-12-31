// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Run with linked native binaries. No desktop, worker, account or Core needed.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync,
  realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";

const build = resolve(process.argv[2] || "target/debug");

test("the installed add-on can find both helpers and revoke its copy", t => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "Cerebro ü ")));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const profile = join(root, "Herdr profile");
  const pkg = join(root, "add-on");
  const bin = join(pkg, "bin");
  const exe = join(pkg, "cerebro");
  const helper = join(profile, "private-room", "helper");
  const main = join(profile, "layouts", "main.json");
  const keys = join(profile, "keys.json");
  const env = {
    HOME:root, TMPDIR:root, XDG_RUNTIME_DIR:root, HERDR_APP_HOME:profile,
    PATH:"/usr/bin:/bin", XDG_CONFIG_HOME:join(root, "config")
  };
  const run = (program, ...args) => execFileSync(program, args, {
    cwd:root, env, encoding:"utf8", stdio:"pipe", timeout:60000
  }).trim();
  for (const dir of [bin, join(profile,"layouts")]) {
    mkdirSync(dir, {recursive:true, mode:0o700});
  }
  const layout = readFileSync(new URL("../../desktop/defaults/layouts/main.json", import.meta.url));
  writeFileSync(main, layout);
  writeFileSync(keys, '{"global":{"ctrl-f":"app.palette"}}');
  copyFileSync(join(build,"cerebro"), exe);
  for (const tool of ["chat-observer", "chat-branch"]) {
    copyFileSync(join(build,tool), join(bin,tool));
  }
  // The Linux bundle requires two additional executables. Never run them.
  if (process.platform==="linux") {
    for (const file of ["open", "cerebro-media"]) copyFileSync("/bin/false", join(pkg,file));
  }
  const version = run(exe,"--version").split(" ")[1];
  if (process.platform==="darwin") {
    assert.throws(() => run(exe), err => err.status===2 && err.stderr.includes("--install-herdr"));
    assert.equal(existsSync(join(profile,"private-room")),false);
  }
  run(exe,"--install-herdr","--dry-run");
  assert.equal(existsSync(helper),false);
  run(exe,"--install-herdr");
  const check = () => run(helper,"--gallery-check",version,profile);
  assert.equal(check(),version);
  assert.equal(JSON.parse(run(helper,"--ticket")).dir,join(root,"cerebro"));
  for (const mod of ["agent","direct","matrix","views"]) {
    assert.ok(existsSync(join(profile,"mods","cerebro-"+mod,"desktop.js")));
  }
  assert.equal(JSON.parse(readFileSync(keys,"utf8")).global["ctrl-f"],"app.palette");
  for (const tool of ["chat-observer", "chat-branch"]) {
    const path = join(bin,tool);
    renameSync(path,path+".moved");
    assert.throws(check, err => err.stdout.trim()==="package-missing");
    renameSync(path+".moved",path);
    assert.equal(check(),version);
  }
  assert.match(run(exe,"--install-herdr"),/\b0 file changes/);
  run(exe,"--uninstall-herdr");
  assert.equal(existsSync(helper),false);
  assert.deepEqual(readFileSync(main),layout);
  assert.deepEqual(JSON.parse(readFileSync(keys,"utf8")),{global:{"ctrl-f":"app.palette"}});
});
