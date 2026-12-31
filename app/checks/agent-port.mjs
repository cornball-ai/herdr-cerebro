// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Exercise the same sibling lookup Herdr uses without a real account,
// terminal, provider CLI or user journal. Run against native binaries.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import { stageAgent } from "../scripts/stage-agent.mjs";

const build = resolve(process.argv[2] || "target/debug");

test("the reader finds the packaged observer without a shell or PATH", t => {
  const root = mkdtempSync(join(tmpdir(), "Cerebro chat ü "));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const profile = join(root, "Herdr");
  const {reader, observer, branch} = stageAgent(build, profile);
  assert.throws(() => stageAgent(build, profile), {code:"EEXIST"});
  for (const file of ["layouts/cerebro-agent.json", "keys.json",
    "mods/cerebro-agent/mod.json", "mods/cerebro-views/mod.json"]) {
    JSON.parse(readFileSync(join(profile, file), "utf8"));
  }
  const env = {
    HOME:root, USERPROFILE:root, CODEX_HOME:join(root, "Codex"), CLAUDE_CONFIG_DIR:join(root, "Claude"),
    PATH:root, SystemRoot:process.env.SystemRoot, TMPDIR:root, TMP:root, TEMP:root, XDG_RUNTIME_DIR:root
  };
  const run = (exe, ...args) => execFileSync(exe, args, {
    env, cwd:root, encoding:"utf8", timeout:15000, windowsHide:true
  }).trim();
  const version = JSON.parse(run(reader, "--host-version"));
  assert.equal(run(observer, "--version"), "chat-observer " + version);
  assert.equal(run(branch, "--version"), "chat-branch " + version);

  const ticket = JSON.parse(run(reader, "--ticket"));
  if (process.platform === "win32") {
    assert.match(ticket.error, /Use Terminal/);
    assert.match(JSON.parse(run(reader,"--compose","test")).error, /Use Terminal/);
    assert.equal(ticket.dir, undefined);
  } else {
    // Exercise the private file handoff without sending anything to Core.
    assert.equal(ticket.dir, join(root, "cerebro"));
    const draft = join(ticket.dir, ticket.id + ".draft");
    const selected = join(root, "test ü.txt");
    writeFileSync(selected, "sample");
    writeFileSync(draft, JSON.stringify({path:selected}), {flag:"wx", mode:0o600});
    const file = JSON.parse(run(reader, "--file", ticket.id));
    assert.equal(file.path, selected);
    assert.equal(file.bytes, 6);
    assert.equal(typeof JSON.parse(run(reader, "--file", ticket.id)).error, "string");
  }

  const id = "22222222-2222-4222-8222-222222222222";
  const text = "Hello 🌽";
  const thread = (provider, source, session) =>
    JSON.parse(run(reader, "--thread", "", provider, source, session));
  const cases = [
    ["claude", "42", join(env.CLAUDE_CONFIG_DIR, "projects", "test"), id + ".jsonl", [
      {type:"user", sessionId:id, message:{role:"user", content:text}}
    ]],
    ["codex", id, join(env.CODEX_HOME, "sessions"), "rollout-test-" + id + ".jsonl", [
      {type:"session_meta", payload:{id}},
      {type:"response_item", payload:{type:"message", role:"user", content:[{type:"input_text", text}]}}
    ]]
  ];
  mkdirSync(join(env.CLAUDE_CONFIG_DIR, "sessions"), {recursive:true});
  writeFileSync(join(env.CLAUDE_CONFIG_DIR, "sessions", "42.json"), JSON.stringify({pid:42, sessionId:id}));
  for (const [provider, source, dir, file, records] of cases) {
    mkdirSync(dir, {recursive:true});
    const raw = records.map(row => JSON.stringify(row) + "\r\n").join("");
    const path = join(dir, file);
    writeFileSync(path, raw);
    const result = thread(provider, source, id);
    assert.equal(result.session, id, provider);
    assert.equal(result.rows.length, 1);
    assert.equal(result.rows[0].text, text);
    assert.equal(result.rows[0].mine, true);
    assert.equal(result.rows[0].point.split("-")[0], String(Buffer.byteLength(raw)));
    const mismatch = thread(provider, source, "33333333-3333-4333-8333-333333333333");
    assert.equal(mismatch.threadChanged, true);
    assert.equal(mismatch.rows, undefined);
    assert.equal(readFileSync(path, "utf8"), raw);
  }
});
