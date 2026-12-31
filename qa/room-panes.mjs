// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Run under Xvfb and a temporary dbus session. Only the built-in room fixture is used.
import assert from 'node:assert/strict';
import {execFile, spawn} from 'node:child_process';
import {copyFile, mkdir, mkdtemp, readFile, writeFile} from 'node:fs/promises';
import {join, dirname, isAbsolute} from 'node:path';
import {promisify} from 'node:util';
import {randomUUID} from 'node:crypto';
import {setTimeout as delay} from 'node:timers/promises';

const [binary, inputs] = process.argv.slice(2);
const hc = process.env.HC_BIN;
assert([binary, inputs, hc].every(x => isAbsolute(x)));
const home = await mkdtemp('/tmp/room-panes-');
console.log('Fixture', home);
const env = {
  HOME:home, XDG_CONFIG_HOME:join(home,'config'), XDG_STATE_HOME:join(home,'state'),
  XDG_DATA_HOME:join(home,'data'), XDG_RUNTIME_DIR:join(home,'runtime'),
  HERDR_APP_HOME:join(home,'workspace'), HC_SESSION:'test-'+randomUUID(),
  HERDR_APP_NO_UPDATE:'1', HERDR_CORE_DIRS:dirname(hc), HERDR_APP_NO_SOUND:'1',
  CEREBRO_RUST_PREVIEW:'1', TWAYBLADE_HERDR:'1', TWAYBLADE_HERDR_KEYRING:randomUUID(),
  CEREBRO_SESSION_HELPER:join(home,'missing-helper'), PATH:dirname(hc)+':/usr/bin:/bin',
  USER:process.env.USER, LANG:'C.UTF-8', TERM:'xterm-256color', SHELL:'/bin/bash',
  DISPLAY:process.env.DISPLAY, XAUTHORITY:process.env.XAUTHORITY,
  DBUS_SESSION_BUS_ADDRESS:process.env.DBUS_SESSION_BUS_ADDRESS,
  HTTP_PROXY:'http://127.0.0.1:1', HTTPS_PROXY:'http://127.0.0.1:1',
};
for (const dir of [env.HERDR_APP_HOME, env.XDG_RUNTIME_DIR]) await mkdir(dir,{mode:0o700});
await writeFile(join(env.HERDR_APP_HOME,'shared.json'),'{"frame.welcomed":true}');
const exec = promisify(execFile);
const run = async (cmd,...args) =>
  (await exec(cmd,args.map(String),{env,cwd:home,timeout:10000})).stdout;
const app = (...args) => run(binary,...args);
const gui = (...args) => run(inputs,...args);
const shot = async name => {
  await delay(350);
  await app('shot',join(home,name+'.png'));
  await writeFile(join(home,name+'.json'),await app('ls'));
};
const chord = key => gui('down','Control_L','down','Shift_L','key',key,'up','Shift_L','up','Control_L');
const ui = spawn(binary,['--cerebro-demo'],{env,cwd:home,stdio:['ignore','ignore','pipe']});
ui.stderr.on('data',s=>process.stdout.write(s));
try {
  for (let i=0; i<50; i++) {
    if (await app('ls').catch(()=>'')) break;
    await delay(250);
  }
  await delay(950);
  await app('do','overlay.close','--id','frame-welcome').catch(()=>{});
  const geometry=await run('xwininfo','-name','Cerebro');
  const metric=name=>Number(geometry.match(new RegExp(name+':\\s*(-?\\d+)'))[1]);
  const x=metric('Absolute upper-left X'), y=metric('Absolute upper-left Y');
  const width=metric('Width'), height=metric('Height');
  const click=(left,top)=>gui('click',x+left,y+top);
  console.log('Size',width,height);
  const current = async () => {
    const space = JSON.parse(await app('ls')).spaces.find(s => s.active);
    return {space, tab:space.tabs.find(t=>t.active)};
  };
  const check = async (condition, label) => {
    for (let i=0; i<35; i++) {
      const state = await current();
      if (condition(state)) return state;
      await delay(150);
    }
    throw Error('Timed out: '+label);
  };
  await shot('start');
  await click(130,115);
  const {space:room,tab:chat} = await check(s=>s.space.name==='Critique','sample Matrix room');
  await shot('room');
  await gui('move',x+470,y+19);
  await shot('hover');
  await click(width-49,18);
  const {tab:shell} = await check(s=>s.space.id===room.id && s.tab.terminals.length===1,
    'click Terminal in the room header');
  const address = shell.terminals[0].terminal;
  await shot('shell');
  const back = () => check(s=>s.space.id===room.id && s.tab.id===chat.id,'original room');
  await chord('space');
  await back();
  await shot('return');
  await chord('space');
  await check(s=>s.tab.id===shell.id && s.tab.terminals[0]?.terminal===address &&
    s.space.tabs.length===2,'reuse room terminal');
  console.log('PASS Terminal button and Ctrl+Shift+Space round trip reused one shell');
  await delay(300);
  await chord('space');
  await back();
  await delay(350);
  await chord('o');
  await check(s=>s.tab.id===chat.id && s.tab.terminals.length===1,'split right');
  await shot('right');
  await chord('space');
  await shot('focus');
  await chord('e');
  await check(s=>s.tab.id===chat.id && s.tab.terminals.length===2,'split down');
  await shot('down');
  console.log('PASS both split shortcuts kept the Matrix room in its original tab');

  await app('do','tab.select','--id',shell.id);
  await delay(400);
  await chord('e');
  const {tab:stack} = await check(s=>s.tab.id===shell.id && s.tab.terminals.length===2,'stacked shell panes');
  assert.equal(stack.terminals[0].terminal,address);
  const lower = stack.terminals[1].terminal;
  await writeFile(join(home,'completionfixtureabc'),'');
  await delay(700);
  await click(500,215);
  await delay(400);
  const type = async text => {
    for (const k of text) await gui('key',k===' '?'space':k);
  };
  await type('cat completionfi');
  await delay(300);
  const read = term => run(hc,'read',term);
  assert.match(await read(address),/cat completionfi/);
  await gui('key','Tab');
  await delay(400);
  await type('z');
  await shot('autocomplete');
  const topText = await read(address);
  const bottomText = await read(lower);
  assert.ok(!bottomText.trim().endsWith('z'),'Tab transferred focus to the bottom terminal');
  assert.match(topText,/completionfixtureabc\s*z/,'Tab should complete the filename and keep focus');
  await gui('down','Control_L','key','Tab','up','Control_L');
  await back();
  console.log('PASS Tab completed a filename in the top shell and Ctrl+Tab changed tabs');
  const byPage = async (key,id) => {
    await delay(300);
    await gui('down','Control_L','key',key,'up','Control_L');
    await check(s=>s.space.id===room.id && s.tab.id===id,'Ctrl+'+key+' inside the original Space');
  };
  await byPage('Page_Down',shell.id);
  await byPage('Page_Up',chat.id);
  console.log('PASS Ctrl+Page Down and Ctrl+Page Up changed tabs within the room Space');

  if (process.argv.includes('--r')) {
    // Same layout as a conversation on the left with two stacked terminals on the right.
    await click(width-120,210);
    await chord('e');
    const {tab:right} = await check(s=>s.tab.terminals.length===3,'right-hand stack');
    await shot('before-r');
    const [upper,consolePane] = right.terminals.slice(-2);
    const low = consolePane.terminal;
    const until = async (addr, pattern) => {
      for (let i=0;i<48;i++) {
        if(pattern.test(await read(addr))) return;
        await delay(100);
      }
      throw Error('Missing '+pattern+' in '+addr+' '+(await read(addr)).slice(-300));
    };
    const scriptSwitch=()=>click(width-43,61);
    const ctrl = key=>gui('down','Control_L','key',key,'up','Control_L');
    // A split terminal provides the editor even before the lower process starts.
    await scriptSwitch();
    await shot('early');
    await type('988');
    assert.doesNotMatch(await read(upper.terminal),/988/,'Script button missing above a shell');
    await gui('move',x+948,y+62);
    await shot('pane-hover');
    await click(1150,62);
    await shot('after-pane-close');
    const original=right.terminals.map(t=>t.terminal);
    const sameStack = async () => {
      const {tab}=await current();
      assert.equal(tab.id,chat.id,'closing Script removed the enclosing tab');
      assert.deepEqual(tab.terminals.map(t=>t.terminal),original,'closing Script removed a terminal');
    };
    await sameStack();
    await type('111');
    await until(upper.terminal,/111\s*$/);
    await ctrl('u');
    console.log('PASS the pane close button restored the original terminal and kept every split');
    await scriptSwitch();
    await shot('opened-again');
    await ctrl('w');
    await shot('closed');
    await sameStack();
    console.log('PASS Ctrl+W in Script kept the window and original tab');
    console.log('PASS Script opened in the pane header before starting R');
    let lastPid;
    const startR = async () => {
      await run(hc,'send',low,'R --vanilla --quiet');
      await until(low,/>\s*$/);
      // The prompt can arrive before Core detects the foreground process.
      for (let i=0;i<40;i++) {
        const term = JSON.parse(await run(hc,'get',low,'--json'));
        if (term.foreground?.name === 'R' && term.foreground.pid !== lastPid) {
          lastPid = term.foreground.pid;
          return;
        }
        await delay(100);
      }
      throw Error('Core did not report a foreground R process');
    };
    await startR();
    await shot('ready-r');
    await scriptSwitch();
    await shot('editor');
    await ctrl('Return');
    await until(low,/\[1\] 988\s+>/);
    console.log('PASS Ctrl+Enter ran the preserved unsaved draft without opening a file');
    await ctrl('a');
    await type('123');
    await gui('key','Return');
    await type('456');
    await gui('key','Up');
    await ctrl('Return');
    await shot('ran');
    await until(low,/\[1\] 123\s+>/);
    assert.doesNotMatch(await read(low),/\[1\] 456/);
    await ctrl('Return');
    await until(low,/\[1\] 456\s+>/);
    assert.doesNotMatch(await read(upper.terminal),/123|456/);
    console.log('PASS Ctrl+Enter ran the editor line in R below and advanced to the next line');
    await shot('ran-twice');
    const local = join(home,'trial.r');
    await ctrl('s');
    await shot('path');
    await type('trial');
    await gui('key','period','key','r');
    await ctrl('s');
    await shot('saved');
    assert.equal(await readFile(local,'utf8'),'123\n456');
    await writeFile(local,'n <- 6\nn * 7');
    await ctrl('o');
    await shot('load-path');
    await gui('key','Return');
    await shot('loaded');
    await ctrl('a');
    await ctrl('Return');
    await until(low,/\[1\] 42\s+>/);
    await shot('selection');
    console.log('PASS Ctrl+S saved the editor locally and Ctrl+Enter ran a multiline selection');
    await scriptSwitch();
    await shot('restored-terminal');
    await scriptSwitch();
    await shot('restored-script');
    await ctrl('a');
    await type('789');
    await writeFile(local,'external edit');
    await ctrl('s');
    await shot('changed-file');
    assert.equal(await readFile(local,'utf8'),'external edit');
    console.log('PASS Save preserved an external change');
    await click(921,604);
    await type('33');
    await until(low,/> 33\s*$/);
    await click(871,172);
    await ctrl('Return');
    await shot('busy');
    assert.match(await read(low),/> 33\s*$/,'an unfinished console line was changed');
    await click(921,604);
    await ctrl('u');
    await until(low,/>\s*$/);
    await click(871,172);
    console.log('PASS Ctrl+Enter left unfinished R console input intact');
    await run(hc,'send',low,'q("no")');
    await until(low,/\$\s*$/);
    await ctrl('Return');
    await shot('stopped');
    assert.doesNotMatch(await read(low),/789/,'the shell received editor text');
    await startR();
    await ctrl('Return');
    await shot('replaced');
    assert.doesNotMatch(await read(low),/789/,'a different R process received code');
    await scriptSwitch();
    await scriptSwitch();
    await ctrl('Return');
    await until(low,/\[1\] 789\s+>/);
    console.log('PASS switching views kept the draft and replacing R required an explicit reconnect');

    if (process.argv.includes('--nested')) {
      // A real inner R on a separate PTY. Core sees only the outer program,
      // as with a manually opened SSH session. No network or user profiles.
      await run(hc,'send',low,'q("no")');
      await until(low,/\$\s*$/);
      await copyFile('/usr/bin/script',join(home,'ssh'));
      await run(hc,'send',low,"./ssh -qec 'R --vanilla --quiet' /dev/null");
      await until(low,/>\s*$/);
      let name;
      for (let i=0;i<40;i++) {
        name=JSON.parse(await run(hc,'get',low,'--json')).foreground?.name;
        if(name==='ssh') break;
        await delay(100);
      }
      assert.equal(name,'ssh');
      await scriptSwitch();
      await click(888,173);
      await gui('down','Control_L','down','Alt_L','key','r','up','Alt_L','up','Control_L');
      await shot('setup');
      await ctrl('a');
      await type('32491');
      await ctrl('Return');
      await shot('unbound');
      assert.doesNotMatch(await read(low),/32491/,'unmarked nested prompt received code');
      await click(842,409);
      await click(921,604);
      await chord('v');
      await shot('pasted');
      await gui('key','Return');
      await until(low,/R\[\d+\]>\s*$/);
      await click(904,132);
      await shot('connected');
      await ctrl('Return');
      await until(low,/\[1\] 32491\s+R\[\d+\]>/);
      await shot('nested');
      console.log('PASS Ctrl+Alt+R opened Script and a nested R session accepted input only after setup');
      console.log('PASS Ctrl+Enter used the SSH prompt without a separate Connect click');
      await run(hc,'send',low,"options(prompt='R[1]> ')");
      await until(low,/R\[1\]>\s*$/);
      await ctrl('a');
      await type('18765');
      await ctrl('Return');
      await shot('remote-replaced');
      assert.doesNotMatch(await read(low),/18765/,'a changed inner R prompt received code');
      console.log('PASS changing the inner process marker invalidated the SSH target');
    }
  }

  // A different room starts without a tab strip. Exercise the hover toolbar.
  await delay(450);
  await click(118,177);
  const {space:other} = await check(s=>s.space.id!==room.id && s.space.tabs.length===1,'second room');
  await gui('move',x+480,y+17);
  await delay(450);
  await click(width-198,17);
  await check(s=>s.space.id===other.id && s.tab.terminals.length===1,'header split right');
  await shot('button');
  console.log('PASS single-room header split button opened a shell beside the room');
} finally {
  if (ui.exitCode === null) ui.kill('SIGTERM');
  await run(hc,'server','stop').catch(()=>{});
}
