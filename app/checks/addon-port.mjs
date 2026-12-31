// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Run with linked native binaries. No desktop, account or Core needed.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync,
  realpathSync, renameSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import { stageAddon } from "../scripts/stage-addon.mjs";

const build = resolve(process.argv[2] || "target/debug");
const windows = process.platform==="win32";
const suffix = windows ? ".exe" : "";

test("the installed add-on can find both helpers and revoke its copy", t => {
  const base = windows ? process.env.LOCALAPPDATA : tmpdir();
  const root = realpathSync(mkdtempSync(join(base, "Cerebro ü ")));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const profile = join(root, "Herdr profile");
  const pkg = join(root, "add-on");
  const bin = join(pkg, "bin");
  const exe = join(pkg, "cerebro"+suffix);
  const helper = join(profile, "private-room", "helper"+suffix);
  const main = join(profile, "layouts", "main.json");
  const keys = join(profile, "keys.json");
  const hosted = process.env.RUNNER_ENVIRONMENT==="github-hosted";
  const env = {
    HOME:root, TMPDIR:root, XDG_RUNTIME_DIR:root, HERDR_APP_HOME:profile,
    PATH:windows ? root : "/usr/bin:/bin", XDG_CONFIG_HOME:join(root, "config"),
    TEMP:root, TMP:root, SystemRoot:process.env.SystemRoot
  };
  if (windows) {
    // SHGetKnownFolderPath verifies that the user's AppData folders exist.
    // Preserve the hosted runner's Windows paths. For a local test give
    // the synthetic user an actual profile tree. Herdr stays isolated.
    const account = hosted ? process.env.USERPROFILE : root;
    env.USERPROFILE = account;
    env.APPDATA = hosted ? process.env.APPDATA : join(account,"AppData","Roaming");
    env.LOCALAPPDATA = hosted ? base : join(account,"AppData","Local");
    if (!hosted) {
      for (const dir of [env.APPDATA,env.LOCALAPPDATA]) mkdirSync(dir,{recursive:true});
    }
  }
  const run = (program, ...args) => execFileSync(program, args, {
    cwd:root, env, encoding:"utf8", stdio:"pipe", timeout:60000
  }).trim();
  mkdirSync(join(profile,"layouts"), {recursive:true, mode:0o700});
  const layout = readFileSync(new URL("../../desktop/defaults/layouts/main.json", import.meta.url));
  writeFileSync(main, layout);
  writeFileSync(keys, '{"global":{"ctrl-f":"app.palette"}}');
  assert.throws(() => stageAddon(join(root,"missing"),pkg),{code:"ENOENT"});
  assert.equal(existsSync(pkg),false);
  stageAddon(build,pkg);
  assert.throws(() => stageAddon(build,pkg),{code:"EEXIST"});
  // The Linux bundle requires two additional executables. Never run them.
  if (process.platform==="linux") {
    for (const file of ["open", "cerebro-media"]) copyFileSync("/bin/false", join(pkg,file));
  }
  const version = run(exe,"--version").split(" ")[1];
  if (process.env.CEREBRO_TEST_CHAT_ONLY==="1") {
    const manifest = readFileSync(new URL("../Cargo.toml",import.meta.url),"utf8");
    assert.equal(version,manifest.match(/^version = "([^"]+)"/m)[1]);
    const exported = join(root,"exported");
    run(exe,"--export-herdr",exported);
    const guide = readFileSync(join(exported,"README.md"),"utf8");
    assert.ok(guide.includes("releases/tag/v"+version));
    assert.ok(!guide.includes("linux-x86_64.tar.gz"));
    const host = JSON.parse(run(exe,"--host-version"));
    for (const name of ["chat-observer","chat-branch"]) {
      assert.equal(run(join(bin,name+suffix),"--version"),name+" "+host);
    }
    assert.deepEqual(JSON.parse(run(exe,"--features")), {
      matrix:true, "agent-chat":true, calls:false, nvenc:false, replide:false
    });
    t.diagnostic("Matrix and Agent Chat enabled. Calls, NVENC and Replide omitted.");
  }
  if (process.platform==="darwin" || windows) {
    assert.throws(() => run(exe), err => err.status===2 && err.stderr.includes("--install-herdr"));
    assert.equal(existsSync(join(profile,"private-room")),false);
  }
  run(exe,"--install-herdr","--dry-run");
  assert.equal(existsSync(helper),false);
  if (windows) {
    const lock = join(profile,".cerebro-install.lock");
    assert.equal(existsSync(lock),false);
    writeFileSync(lock,"occupied",{flag:"wx"});
    assert.throws(() => run(exe,"--install-herdr"), err =>
      err.status===1 && err.stderr.includes(".cerebro-install.lock"));
    assert.equal(readFileSync(lock,"utf8"),"occupied");
    unlinkSync(lock);
    const mods = join(profile,"mods");
    const other = join(root,"unrelated");
    mkdirSync(other);
    symlinkSync(other,mods,"junction");
    assert.throws(() => run(exe,"--install-herdr"), err => err.status===1);
    unlinkSync(mods);
    assert.equal(existsSync(join(other,"cerebro-matrix")),false);
    // Synthetic, empty directory only. Never change the account or its profile.
    mkdirSync(mods);
    execFileSync(join(process.env.SystemRoot,"System32","icacls.exe"),
      [mods,"/grant","*S-1-1-0:(OI)(CI)(R)"]);
    assert.throws(() => run(exe,"--install-herdr"), err =>
      err.status===1 && err.stderr.includes("private to it"));
    rmSync(mods,{recursive:true});
    assert.equal(existsSync(helper),false);
  }
  run(exe,"--install-herdr");
  const check = () => run(helper,"--gallery-check",version,profile);
  assert.equal(check(),version);
  if (windows) {
    const alias = profile[0].toLowerCase()+profile.slice(1).replaceAll("\\","/")+"/";
    assert.equal(run(helper,"--gallery-check",version,alias),version);
    assert.match(run(exe,"--install-herdr","--home",alias),/\b0 file changes/);
    assert.throws(() => run(helper,"--gallery-check",version,root));
  }
  // Only a disposable Windows runner may use the account's runtime directory.
  const isolated = !windows || hosted;
  if (isolated) {
    const expected = windows ? join(base,"CerebroRun") : join(root,"cerebro");
    const ticket = JSON.parse(run(helper,"--ticket"));
    assert.equal(ticket.dir,expected);
    const draft = join(ticket.dir,ticket.id+".draft");
    // A bad pin must consume the ticket and fail before contacting Core.
    try {
      writeFileSync(draft,JSON.stringify({text:"fixture",pin:null}),{flag:"wx", mode:0o600});
      assert.match(JSON.parse(run(helper,"--compose",ticket.id)).error,/agent changed/);
      assert.equal(existsSync(draft),false);
    } finally {
      rmSync(draft,{force:true});
    }
  }
  for (const mod of ["agent","direct","matrix","views"]) {
    assert.ok(existsSync(join(profile,"mods","cerebro-"+mod,"desktop.js")));
  }
  assert.equal(JSON.parse(readFileSync(keys,"utf8")).global["ctrl-f"],"app.palette");
  for (const tool of ["chat-observer", "chat-branch"]) {
    const path = join(bin,tool+suffix);
    renameSync(path,path+".moved");
    assert.throws(check, err => err.stdout.trim()==="package-missing");
    renameSync(path+".moved",path);
    assert.equal(check(),version);
  }
  assert.match(run(exe,"--install-herdr"),/\b0 file changes/);
  if (isolated) {
    // Keep both socket names short even on a Mac with a long TMPDIR.
    if (!windows) {
      const runtime = realpathSync(mkdtempSync("/tmp/cb-"));
      t.after(() => rmSync(runtime,{recursive:true,force:true}));
      env.TMPDIR = env.XDG_RUNTIME_DIR = runtime;
    }
    // The worker rejects a foreign settings namespace before it reads accounts.
    // The second request goes through the separate, idle call-control socket.
    const start = Date.now();
    const probe = run(helper,"--panel","settings","fixture","list","");
    assert.equal(JSON.parse(probe).error,"Could not read or save the private settings.");
    // A worker that inherits the helper's stdout or stderr keeps the caller
    // waiting until the 28-second idle exit. It must still be running below.
    const elapsed = Date.now()-start;
    t.diagnostic("Cold worker reply in "+elapsed+" ms.");
    assert.ok(elapsed<15000,"The helper held its caller open after replying.");
    assert.deepEqual(JSON.parse(run(helper,"--panel","call-bar","","","")),{call:null});
    t.diagnostic("The installed worker answered on the settings and call-control sockets.");
  } else {
    t.diagnostic("Skipping the Windows runtime folder outside a hosted runner.");
  }
  run(exe,"--uninstall-herdr");
  assert.equal(existsSync(helper),false);
  assert.equal(existsSync(join(profile,".cerebro-install.lock")),false);
  assert.deepEqual(readFileSync(main),layout);
  assert.deepEqual(JSON.parse(readFileSync(keys,"utf8")),{global:{"ctrl-f":"app.palette"}});
});
