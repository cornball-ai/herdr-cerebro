// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import test from "node:test";
import assert from "node:assert/strict";
import { reactionItems, ReactionEchoes } from "./timeline.js";

test("a delayed echo cannot undo a confirmed click or leak across rooms", () => {
  const echoes=new ReactionEchoes();
  const rows=[{event:"$a"}];
  const change={key:"one",target:"$a",emoji:"👍",enabled:true};
  echoes.add(change,0);
  echoes.add({...change,key:"two",emoji:"🎉"},50);
  assert.equal(echoes.merge(undefined,"one",60),undefined);
  assert.deepEqual(echoes.merge([{event:"$other"}],"one",70),[{event:"$other"}]);
  assert.equal(echoes.merge(rows,"two",80)[0].reactions[0].key,"🎉");
  assert.equal(echoes.merge(rows,"three",90),rows);
  const stale=echoes.merge(rows,"one",200);
  assert.equal(stale[0].reactions[0].mine,true);
  assert.equal(echoes.merge(stale,"one",300),stale);
  assert.equal(echoes.merge(rows,"one",400),rows);
  echoes.add(change,500);
  echoes.add({...change,enabled:false},600);
  assert.deepEqual(echoes.merge(stale,"one",700)[0].reactions,[]);
  assert.equal(echoes.merge(rows,"two",800)[0].reactions[0].key,"🎉");
  echoes.add(change,1000);
  assert.ok(echoes.expired(12000));
  assert.equal(echoes.merge(rows,"one",12000),rows);
});

test("reaction preview is scoped, reversible, and never counts a sync echo twice", () => {
  const pending={key:"one",target:"$a",emoji:"👍",enabled:true};
  const rows=[{event:"$a",reactions:[{key:"👍",count:1,others:["Ada"],mine:false}]},{event:"$b"}];
  const preview=reactionItems(rows,"one",pending);
  assert.equal(rows[0].reactions[0].count,1);
  assert.deepEqual(preview[0].reactions,[{key:"👍",count:2,others:["Ada"],mine:true}]);
  assert.equal(preview[1],rows[1]);
  assert.equal(reactionItems(preview,"one",pending),preview);
  assert.equal(reactionItems(rows,"two",pending),rows);
  assert.equal(reactionItems(rows,"one",null),rows);
  assert.equal(reactionItems(rows,"one",{...pending,target:"unknown"}),rows);
  assert.deepEqual(reactionItems(preview,"one",{...pending,enabled:false}),rows);
  const first=reactionItems([{event:"$a"}],"one",pending);
  assert.equal(first[0].reactions[0].count,1);
  assert.deepEqual(reactionItems(first,"one",{...pending,enabled:false})[0].reactions,[]);
});
import { insertEmoji, searchEmoji, shortcodeAt } from "./shortcodes.js";
import { AgentHistory, readFailure, installOnHost } from "./history.js";
import { pendingInputs } from "./pending.js";
import { submission } from "./lines.js";
import { chatPane, callTools, CallPreview, findRequested, confirmation, liveCaptions, ReadMarker } from "./pane.js";

test("a visible room gets one prompt acknowledgement per stable revision", () => {
  const read=new ReadMarker();
  assert.equal(read.due(null),false);
  assert.equal(read.due("first"),false);
  assert.equal(read.due("first"),true);
  assert.equal(read.due("first"),false);
  assert.equal(read.due("next"),false);
  assert.equal(read.due(null),false);
  assert.equal(read.due("next"),false);
  assert.equal(read.due("changed"),false);
  assert.equal(read.due("changed"),true);
  assert.equal(read.due("changed"),false);
});

test("confirmation stays by the selected icon and expires on a room or call change",()=>{
  const d={key:"a",peer:true,encrypted:true,call:{phase:"start",canShareCamera:true}};
  const dial={key:"a",phase:"start"};
  assert.deepEqual(confirmation(d,dial,false,800),{label:"Call",pad:95});
  assert.equal(confirmation(d,{...dial,video:true},false,800).pad,129);
  assert.equal(confirmation({...d,peer:false},dial,false,225).label,"Call everyone");
  for (const changes of [{key:"b"},{offline:true},{encrypted:false},{call:{phase:"join"}}])
    assert.equal(confirmation({...d,...changes},dial,false,800),null);
  assert.equal(confirmation(d,dial,true,800),null);
  const call={phase:"here",session:"new",captions:[{text:"word"}]};
  assert.equal(liveCaptions({...d,call}),call);
  for (const changes of [{peer:false},{encrypted:false},{offline:true},{call:{...call,phase:"ended"}}])
    assert.equal(liveCaptions({...d,call,...changes}),null);
});

test("room toolbar follows the encrypted room and available camera", () => {
  const d={key:"bound",encrypted:true,call:{phase:"start",canShareCamera:true}};
  const off={call:false,camera:false};
  assert.deepEqual(callTools(d),{call:true,camera:true});
  assert.deepEqual(callTools({...d,call:{phase:"join"}}),{call:true,camera:false});
  assert.deepEqual(callTools(d,true),off);
  for (const change of [{key:null},{offline:true},{encrypted:false},{call:{phase:"busy"}},{call:null}])
    assert.deepEqual(callTools({...d,...change}),off);
});
import { groupReplies, threadSummary, threadDraftKey, matchingEvents, nextPageMatch, sideWidth, roomThreads,
  RoomSearch, pageAnchor, matchCount } from "./timeline.js";
import { absolute, machine, decision, documentFor, encoded } from "./document.js";

test("panels leave a readable room or use the entire narrow pane", () => {
  assert.equal(sideWidth(700,false),0);
  assert.equal(sideWidth(800,false),324);
  assert.equal(sideWidth(800,true),0);
  assert.equal(sideWidth(920,true),444);
  assert.equal(sideWidth(2000,true),532);
});

test("threads list orders by reply activity and recovers off-page titles", () => {
  const list = roomThreads([{event:"topic",text:"First"},{event:"quote",reply:{event:"topic"}},
    {thread:"topic",event:"reply",time:2,text:"A"},
    {thread:"earlier",event:"recent",time:3,text:"B"}],{earlier:{text:"Earlier\nquestion"}});
  assert.deepEqual(list.map(r=>r.title),["Earlier question","First"]);
  assert.equal(list[0].preview,"B");
  assert.equal(list[1].count,"1 reply");
});

test("thread previews preserve the position of topics and leave ordinary quotes alone", () => {
  const rows = Object.freeze([
    {event:"a"}, {event:"b"}, {event:"c",reply:{event:"a"}},
    {event:"d",thread:"a"}, {event:"e",thread:"b",mine:true,text:"Another topic"},
    {event:"f",thread:"a",display:"Sam",text:"Latest\nanswer",reply:{event:"d"}}
  ].map(Object.freeze));
  const main = groupReplies(rows);
  assert.deepEqual(main.items.map(i=>i.event), ["a","b","c"]);
  assert.deepEqual(threadSummary(main.summaries.get("a")),{count:"2 replies",preview:"Sam: Latest answer"});
  assert.deepEqual(threadSummary(main.summaries.get("b")),{count:"1 reply",preview:"You: Another topic"});
  const thread = groupReplies(rows,"a");
  assert.deepEqual(thread.items.map(i=>i.event),["a","d","f"]);
  assert.equal(thread.items[2],rows[5]);
  assert.equal(rows.map(i=>i.event).join(""),"abcdef");
  assert.deepEqual(groupReplies(rows,"c").items,[rows[2]]);
  assert.deepEqual(groupReplies(rows,"absent").items,[]);
});

test("thread drafts and attachments stay scoped to the account, room and topic", () => {
  const keys = [threadDraftKey("a",null),threadDraftKey("a","question"),
    threadDraftKey("a","other"), threadDraftKey("b","question")];
  assert.equal(keys[0],"a");
  assert.equal(new Set(keys).size,4);
});

test("paging anchors to the visible topic or to an individual open reply", () => {
  const rows = [{event:"a"},{event:"b"},{event:"c"},{event:"d",thread:"a"}];
  const previous = [{event:"old"},...rows.slice(0,3)];
  const grouped = groupReplies(rows).items;
  assert.equal(pageAnchor(grouped,previous,1),"a");
  assert.equal(pageAnchor(grouped,previous,-1),"c");
  assert.equal(pageAnchor(groupReplies(rows,"a").items,rows,-1),"d");
  assert.equal(pageAnchor(grouped,[],1),undefined);
  assert.equal(matchCount({hits:[]},{more:true}),"No matches here");
  assert.equal(matchCount({hits:[]},{newer:true}),"No matches here · Start of room");
  assert.equal(matchCount({hits:[]},{}),"No matches");
});

test("earlier roots get one preview and locked or malformed rows remain accessible", () => {
  const rows = [{event:"a",thread:"older"}, {event:"b",reply:{event:"c"}},
    {event:"c",thread:"c"}, {event:"d",thread:"older",locked:true},
    {event:"e",thread:"older"}, {event:"f",thread:"e"}];
  const grouped = groupReplies(rows);
  assert.deepEqual(grouped.items.map(i=>i.event),["older","b","c","d","f"]);
  assert.equal(grouped.items[0].earlier,true);
  assert.deepEqual(groupReplies(rows,"older").items.map(i=>i.event),["older","a","e"]);
  const root = {event:"older",text:"Original"};
  assert.equal(groupReplies([root,...rows],"older").items[0],root);
});

test("message search uses literal visible text, skips quotes and yields on long histories", async () => {
  const rows = [{event:"a",text:"New EDIT [.*]"}, {event:"b",text:"edit",locked:true},
    {event:"c",text:"ok",reply:{text:"edit"}}, {event:"d",text:"edit",tool:true},
    {event:"e",text:"old\nEdit"}];
  assert.deepEqual(await matchingEvents(rows,"  edIT "), ["a","e"]);
  assert.deepEqual(await matchingEvents(rows,"[.*]"), ["a"]);
  assert.deepEqual(await matchingEvents(rows,"   "), []);
  const page = Array.from({length:400}, (_,i)=>({event:"row"+i,text:"a".repeat(5999)+"Z"}));
  let pauses = 0;
  const hits = await matchingEvents(page,"z",async()=>++pauses);
  assert.equal(hits.length,400);
  assert.ok(pauses>1);
  assert.equal(await matchingEvents(page,"z",async()=>false),null);
});

test("continue past overlapping history without repeating matches or taking new arrivals", () => {
  const page = text => Array.from(text,event=>({event}));
  const prev = page("def"), next = page("abcdefg");
  const hits = ["a","b","d","g"];
  assert.equal(nextPageMatch(prev,next,hits,-1),"b");
  assert.equal(nextPageMatch(prev,next,hits,1),"g");
  assert.equal(nextPageMatch(prev,next,["d","f","g"],-1),undefined);
  assert.equal(nextPageMatch([],next,hits,1),"a");
});

test("picker shortcut is limited to the originating Space, tab and pane and expires", () => {
  const request = {space:"s",tab:"t",pane:"p",at:100};
  assert.ok(findRequested(request,["s","t"],"p",200));
  for (const [space,tab,pane] of [["x","t","p"],["s","x","p"],["s","t","x"]])
    assert.equal(findRequested(request,[space,tab],pane,200),false);
  assert.equal(findRequested(request,["s","t"],"p",2000),false);
  assert.equal(findRequested(null,["s","t"],"p",200),false);
});

function searchRoom(items) {
  let query = "", work;
  const requests = [], handlers = {};
  const cx = {notify(){},timer:{after(){}},sleep:async()=>{},spawn(fn){ work = fn(cx); }};
  const host = {
    data:{items,key:"test",pages:1,more:true}, view:{}, here:()=>true,
    load(...args){ requests.push(args.slice(0,2)); this.pending = true; }
  };
  const search = new RoomSearch(host,{
    on(name,fn){ handlers[name]=fn; }, value:()=>query,
    set_value(text){ query=text; handlers.change(null,cx); }
  });
  search.open(cx);
  return {host,search,cx,requests,
    type(text){ search.input.set_value(text); handlers.submit(null,cx); },
    tick(){ search.tick(cx); return work; },
    receive(items) {
      host.data = {...host.data,items,pages:host.data.pages+host.paging};
      host.pending = false;
    }
  };
}

test("Find jumps through matches then requests older history without text or seen", async () => {
  const rows = ["a","b"].map(event=>({event,text:"Question"}));
  const r = searchRoom(rows);
  r.type("quest");
  await r.tick();
  assert.equal(r.host.view.anchor,"b");
  r.search.move(-1,r.cx);
  assert.equal(r.host.view.anchor,"a");
  r.search.move(-1,r.cx);
  await r.tick();
  assert.deepEqual(r.requests,[["state","pages=2:"]]);
  r.receive([...rows]);
  await r.tick();
  await r.tick();
  assert.deepEqual(r.requests[1],["state","pages=3:"]);
  r.receive([{event:"older",text:"question"},...rows]);
  await r.tick();
  assert.equal(r.host.view.anchor,"older");
  assert.equal(r.search.state.step,null);
  r.search.move(1,r.cx);
  assert.equal(r.host.view.anchor,"a");
});

test("changing the query or closing during a request cancels the old search", async () => {
  const r = searchRoom([]);
  r.type("old");
  await r.tick();
  r.search.move(-1,r.cx);
  await r.tick();
  r.type("new");
  r.receive([{event:"a",text:"old"},{event:"b",text:"new"}]);
  await r.tick();
  assert.equal(r.host.view.anchor,"b");
  r.search.move(-1,r.cx);
  await r.tick();
  r.search.close(r.cx);
  r.receive([{event:"c",text:"new"}]);
  await r.tick();
  assert.equal(r.host.view.anchor,"b");
  assert.equal(r.search.input.value(),"");
  assert.equal(r.search.state,null);
});

test("searching through empty pages pauses after five and stays local offline", async () => {
  const r = searchRoom([]);
  r.type("missing");
  await r.tick();
  r.search.move(-1,r.cx);
  for (let i=0;i<5;i++) {
    await r.tick();
    r.receive([]);
    await r.tick();
  }
  await r.tick();
  assert.equal(r.search.state.step,null);
  r.host.data.offline = true;
  r.search.move(-1,r.cx);
  await r.tick();
  assert.equal(r.requests.length,5);
});

test("setup requires a missing reader, click and matching remote terminal", async () => {
  const pin = {machine:"build"};
  const requests = [];
  let reads = 0;
  const chat = {pin,rows:[],reset(){},sameThread(p){return p===this.pin;},read(){reads++;}};
  const cx = {notify(){}};
  const send = async args => {requests.push(args);return {ready:true};};
  readFailure(chat,{setup:true},false,false);
  assert.equal(chat.setup,undefined);
  readFailure(chat,{setup:true},true,false);
  const offer = chat.setup;
  assert.equal(offer.pin,pin);
  assert.deepEqual(requests,[]);
  chat.pin = {machine:"other"};
  await installOnHost(chat,offer,send,cx);
  assert.deepEqual(requests,[]);
  chat.pin = pin;
  await Promise.all([installOnHost(chat,offer,send,cx),installOnHost(chat,offer,send,cx)]);
  assert.deepEqual(requests,[["--install-agent","build"]]);
  assert.equal(reads,1);
  assert.equal(chat.setup,null);
  await installOnHost(chat,offer,send,cx);
  assert.equal(requests.length,1);
  readFailure(chat,{setup:true},true,false);
  const retry = chat.setup;
  await installOnHost(chat,retry,async () => {throw Error("Conflict");},cx);
  assert.equal(retry.message,"Conflict");
  assert.equal(retry.busy,false);
  assert.equal(reads,1);
});

test("only a visible encrypted room can render its own live call", async () => {
  const ui = new CallPreview();
  const room = {key:"one", encrypted:true, call:{phase:"here",preview:"ticket"}};
  const remote = {file:"call-00000000-0000-0000-0000-000000000001.jpg",width:288,height:512};
  const read = async () => ({pictures:{remote,local:{...remote,file:"../other.jpg"}}});
  const tasks = [];
  const cx = {spawn:fn => tasks.push(fn(cx)), notify() {}};
  for (const hidden of [null, {...room,encrypted:false}, {...room,offline:true},
    {...room,call:{phase:"busy",preview:"ticket"}}]) ui.tick(hidden,cx,read);
  assert.equal(tasks.length,0);
  ui.tick(room,cx,read);
  ui.tick(room,cx,read);
  assert.equal(tasks.length,1);
  ui.tick(null,cx,read);
  await tasks.pop();
  assert.equal(ui.frames(room),null);
  ui.tick(room,cx,read);
  await tasks.pop();
  assert.deepEqual(ui.frames(room),{remote,local:null});
  assert.equal(ui.frames({...room,key:"two"}),null);
  assert.equal(ui.frames({...room,call:{phase:"here",preview:"next"}}),null);
  ui.tick(room,cx,async () => {throw Error("expired");});
  await tasks.pop();
  assert.equal(ui.frames(room),null);
});

test("paths stay on the console's machine", () => {
  assert.equal(machine("t1"), null);
  assert.equal(machine("lab/t10"), "lab");
  for (const bad of ["", "/t1", "lab/", "lab/no/t1"]) assert.throws(() => machine(bad));
  assert.equal(absolute("x y.R", "/data"), "/data/x y.R");
  assert.equal(absolute("~/file.R", "/data", "/users/me"), "/users/me/file.R");
  assert.equal(absolute("/etc/test", "/data"), "/etc/test");
  assert.throws(() => absolute("a\0b", "/data"));
});

test("Script keeps the original line endings, BOM and final newline", () => {
  for (const raw of ["", "x", "x\n", "β🙂\n", "\uFEFFa\r\nb\r\n"]) {
    const doc = documentFor("x.R", raw);
    assert.equal(encoded(doc, doc.text), raw);
  }
  assert.equal(encoded(documentFor("x.R","x\r\n"), "y\nz"), "y\r\nz");
  assert.throws(() => documentFor("x", "a\r\nb\n"));
  assert.throws(() => documentFor("x", "x\0y"));
});

test("replace and discard need confirmation, and stale Save As cannot overwrite the original", () => {
  const doc = documentFor("/x.R", "old");
  assert.equal(decision("save", "/other", doc, true, ""), "replace");
  assert.equal(decision("save", "/other", doc, true, null), "save");
  assert.throws(() => decision("save", "/x.R", doc, true, "external"));
  assert.throws(() => decision("save", "/x.R", doc, true, null));
  assert.equal(decision("open", "/y", doc, true, "new"), "discard");
  assert.throws(() => decision("open", "/y", doc, false, null));
});

test("Ctrl+Enter uses UTF-16 offsets and advances a single line", () => {
  const line = (source, i) => submission(source, {start:i, end:i});
  assert.deepEqual(line("🙂\r\n42", 1), {text:"🙂", next:4, append:false});
  assert.deepEqual(line("🙂\r\n42", 6), {text:"42", next:6, append:true});
  assert.deepEqual(line("\n42", 0), {text:"", next:1, append:false});
  assert.deepEqual(line("42\n", 3), {text:"", next:3, append:false});
  assert.equal(line("42\n43", 2).text, "42");
});

test("Matrix stays visible beside Script only in its own active local tab", () => {
  const focus = {space:"s", tab:"t", pane:"editor"};
  const spaces = [{active:true, machine:null, id:"s"}];
  const chat = {tab:"t", pane:"room", mod:"cerebro-direct"};
  const editor = {tab:"t", pane:"editor", mod:"replide"};
  const place = ["s","t"];
  assert.equal(chatPane(focus, spaces, [chat,editor]), chat);
  const find = (panes, f = focus, s = spaces) => chatPane(f,s,panes,"room",place);
  assert.equal(find([chat,editor]),chat);
  assert.equal(find([chat,{...editor,zoomed:true}]),null);
  assert.equal(find([{...chat,pane:"other"}]),null);
  assert.equal(find([chat], {...focus,tab:"other"}),null);
  assert.equal(find([chat], focus, [{...spaces[0],machine:"peer"}]),null);
  assert.equal(chatPane(focus,spaces,[chat,{...chat,pane:"other"}]),null);
});

test("a file snapshot belongs to one machine, even with identical paths", () => {
  const doc = documentFor("/x.R","original","peer");
  assert.equal(decision("save",doc.path,doc,true,"original","peer"),"save");
  assert.equal(decision("save",doc.path,doc,true,"original",null),"replace");
  assert.equal(decision("save",doc.path,doc,true,null,"other"),"save");
  assert.throws(() => decision("save",doc.path,doc,true,"changed","peer"));
  assert.equal(doc.on,"peer");
});

test("Ctrl+Enter skips R comments and blank lines while keeping quoted hashes", () => {
  const source = "🙂\r\n  # do not run\r\n\r\n# stop()\nx <- '#' # inline";
  const line = start => submission(source,{start,end:start},"R");
  assert.equal(line(1).next,source.indexOf("x <-"));
  assert.equal(line(5).text,"");
  assert.equal(line(5).next,source.indexOf("x <-"));
  assert.equal(line(source.length).text,"x <- '#' # inline");
  const selected = s => submission(s,{start:0,end:s.length},"R").text;
  assert.equal(selected(source),"🙂\n\nx <- '#' # inline");
  assert.equal(selected("# stop()\n   # 2\n"),"");
  assert.equal(selected("x <- 'a\n# b'\n# c"),"x <- 'a\n# b'");
  const multi = "x <- \"a\n# b\"\n# skip\ny <- 1";
  const mid = multi.indexOf("# b");
  assert.equal(submission(multi,{start:0,end:0},"R").next,mid);
  assert.deepEqual(submission(multi,{start:mid,end:mid},"R"),
    {text:'# b"',next:multi.indexOf("y <-"),append:false});
  const shell = "cat <<END\n# keep\nEND";
  assert.equal(submission(shell,{start:0,end:shell.length},"bash").text,shell);
  assert.equal(submission("#define X",{start:0,end:0},"cling").text,"#define X");
});

test("Ctrl+Enter sends only the selected code in one submission", () => {
  const source = "🙂 x <- 7\r\nx+1\r\nstop()";
  for (const [start, end] of [[3,16],[16,3]]) {
    assert.deepEqual(submission(source, {start,end}), {text:"x <- 7\nx+1"});
  }
});

test("poll errors preserve the viewport, session and draft until the target changes", () => {
  const chat = {
    pin:{address:"t1"},session:"s",view:{anchor:"first"},rows:["row"],draft:"keep",
    reset() { this.pin = null; this.rows = []; this.session = ""; }
  };
  const failure = Error("Timed out");
  readFailure(chat, failure, true, false);
  assert.equal(chat.error, "Timed out");
  assert.equal(chat.pin.address, "t1");
  assert.equal(chat.view.anchor, "first");
  assert.equal(chat.draft, "keep");
  assert.deepEqual(chat.rows, ["row"]);
  for (const changed of [true, false]) {
    const other = {...chat};
    readFailure(other, {threadChanged:changed}, changed, false);
    assert.equal(other.pin, null);
    assert.deepEqual(other.rows, []);
  }
});

function cursor(text, end = text.length) {
  return shortcodeAt(text, {start:end, end});
}

test("search uses aliases and Unicode names, with exact matches first", () => {
  assert.equal(searchEmoji("heart")[0].glyph, "❤️");
  assert.equal(searchEmoji(":THUMBSUP:")[0].glyph, "👍");
  assert.equal(searchEmoji("thumbs up")[0].glyph, "👍");
  assert.equal(searchEmoji("rofl")[0].glyph, "🤣");
  assert.ok(searchEmoji("face").length > 48);
  assert.ok(searchEmoji("red heart").some(hit => hit.glyph === "❤️"));
  assert.deepEqual(searchEmoji("definitely-not-an-emoji"), []);
  assert.deepEqual(searchEmoji("   "), []);
});

test("a closing colon replaces an exact match only", () => {
  assert.equal(cursor("OK :+1:").glyph, "👍");
  assert.equal(cursor("OK :-1:").glyph, "👎");
  assert.equal(cursor("OK :SMILE:").glyph, "😄");
  assert.equal(cursor(":fire").glyph, null);
  assert.equal(cursor(":unknown_code:"), null);
  assert.equal(cursor("try :he").code, "he");
});

test("preserve URLs, times, code, selections and mid-token edits", () => {
  for (const text of ["12:30", "https://example.org/:joy:", "a:heart:",
    "`example :joy:", "```sh\necho :smile:", "hello :x", "word:ab"]) {
    assert.equal(cursor(text), null, text);
  }
  assert.equal(shortcodeAt("ok :joy", {start:0, end:7}), null);
  assert.equal(cursor(":heart:", 4), null);
  assert.equal(cursor("`code` :heart:").glyph, "❤️");
});

test("UTF-16 selection changes only the shortcode, and stale clicks do nothing", () => {
  const before = "👩‍💻 🌱 :roc";
  let selection = {start:before.length, end:before.length};
  let draft = before + " now";
  const input = {
    selected_range:() => selection, value:() => draft,
    set_selected_range:next => { selection = next; },
    replace:glyph => { draft = draft.slice(0, selection.start) + glyph + draft.slice(selection.end); }
  };
  const token = shortcodeAt(draft, selection);
  assert.ok(insertEmoji(input, "🚀", token));
  assert.equal(draft, "👩‍💻 🌱 🚀 now");
  assert.equal(insertEmoji(input, "😄", token), false);
  assert.equal(draft, "👩‍💻 🌱 🚀 now");
});

const session = "aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa";
const tail = ["", "› Current unsent draft", "", session + " · demo"];
const next = "Messages to be submitted after next tool call";
const later = "Messages to be submitted at end of turn";

test("live Codex pending sections preserve order, indentation and wrapped previews", () => {
  const lines = ["older", "• Messages to be submitted after next",
    "  tool call (press esc to interrupt and send", "  immediately)",
    "  ↳ First", "    continuation", "  ↳ Second", "", "• " + later, "  ↳ Third",
    "", "• Queued follow-up inputs", "  ↳ Fourth", "    ⇧← edit last queued message", ...tail];
  assert.deepEqual(pendingInputs(lines, session), [
    {label:next, messages:["First\ncontinuation", "Second"]},
    {label:later, messages:["Third"]},
    {label:"Queued follow-up inputs", messages:["Fourth"]}
  ]);
});

test("ignore history, plain output, changed sessions and the user's own draft", () => {
  const preview = ["• " + next, "  ↳ Example"];
  assert.deepEqual(pendingInputs([...preview, ...tail], "other"), []);
  assert.deepEqual(pendingInputs([...preview, "ordinary output", ...tail], session), []);
  assert.deepEqual(pendingInputs([...preview, ...tail, ...tail], session), []);
  assert.deepEqual(pendingInputs([...preview, "› Draft", "done", ...tail], session), []);
  assert.deepEqual(pendingInputs(["› text", ...preview, tail.at(-1)], session), []);
  assert.deepEqual(pendingInputs(["• " + next, ...tail], session), []);
  assert.deepEqual(pendingInputs(tail, session), []);
});

test("scroll both ways through a growing journal with a bounded window", () => {
  const pages = new AgentHistory();
  const page = i => ({end:String(i), before:i > 1 ? String(i-1) : null, rows:[{text:i}]});
  const apply = (i,d) => pages.apply(page(i),d).map(row=>row.text);
  assert.deepEqual(apply(6,0),[6]);
  assert.throws(()=>apply(4,1));
  for (let i=5; i; i--) {
    assert.equal(apply(i,1)[0],i);
    assert.equal(pages.end,"6");
    assert.ok(pages.pages.length <= 3);
  }
  assert.equal(pages.more,null);
  assert.throws(()=>apply(5,-1));
  for (let i=4; i<=6; i++) assert.deepEqual(apply(i,-1),[i-2,i-1,i]);
  assert.equal(pages.newer,undefined);
  apply(3,1);
  assert.deepEqual(apply(7,2),[7]);
  assert.equal(pages.newer,undefined);
});

test("apply results across a page with no visible agent messages", () => {
  const pages = new AgentHistory();
  pages.apply({end:"3",before:"2",rows:[],completions:[["a","failed"]]},0);
  pages.apply({end:"2",before:"1",rows:[]},1);
  const rows = pages.apply({end:"1",rows:[{callId:"a",status:"running"}]},1);
  assert.equal(rows[0].status,"failed");
});
