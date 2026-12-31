// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

// Run with herdr-app check in a staging directory containing conversation.js and recent.js.
import { searchEmoji, shortcodeAt } from "./shortcodes.js";
import { RoomCreator } from "./create.js";
import { RoomFind, RoomSettings } from "./room.js";
import { groupReplies, reactionItems } from "./timeline.js";
import { bubbleColors, literalText } from "./conversation.js";
import { MemberCard } from "./member.js";
import { callPictures, fileLabel, Media, trackHeights, trackSeek, videoWidth } from "./media.js";
import { pendingInputs } from "./pending.js";
import { providerName } from "./modes.js";
import { theme } from "herdr";
import { View, div } from "gpui-kit";
import { replyPreview, replyHeading, mentionRanges, reactionTooltip, chatBlocks, matrixLink, windowStart, roomDate, roomMatches, messageActions, Conversation, transcriptRows, messageBlocks, isRich, markdownSource } from "./conversation.js";

import { readableTitle, conversationTitle } from "./title.js";
import { senderAvatar, serverMark } from "./avatar.js";
import { splitEmoji, glyphIndex } from "./emoji.js";
import { sidebarRows, withReports, terminalReports, spaceSections, MatrixNotice } from "./recent.js";

function checkMentions() {
  const ids = ["@friend:example.org", "@room"];
  const sample = markdownSource("🙂 **@friend**\n@friend:example.org, a@friend \x60@friend\x60 " +
    "@friends @friend:elsewhere.org https://example.org/@friend @room.");
  const labels = mentionRanges(sample,ids).map(([a,b]) => sample.slice(a,b));
  if (labels.join(" ") !== "@friend @friend:example.org @room" ||
      mentionRanges("@room",[]).length || mentionRanges(" @room".repeat(1000),ids).length !== 32)
    throw Error("Matrix mention highlights");
}

function verifyBody() {
  const sampleText='<img> &lt;\r\n$$\nplain\nsecond';
  if (literalText(sampleText)!=='\\<img\\> \\&lt;  \n\\$\\$  \nplain  \nsecond')
    throw Error("Selectable text must never activate markup or swallow line breaks");
  for (const t of [theme(), {background:"#101010",foreground:"#eeeeee",accent:"#ae81ff",raised:"#303030"},
    {background:"#ffffff",foreground:"#111111",accent:"#1460dd",raised:"#dddddd"}]) {
    const mine=bubbleColors(t,true), theirs=bubbleColors(t,false);
    if (mine.ink!==t.foreground || theirs.ink!==t.foreground || theirs.fill!==t.raised ||
        mine.fill===theirs.fill || !/^#[0-9a-f]{6}$/i.test(mine.fill) ||
        mine.fill===bubbleColors({...t,accent:"#c35532"},true).fill)
      throw Error("Message colors must follow the active palette");
  }
  const dim={background:"#404040",foreground:"#ffffff",accent:"#ffffff",selected:"#505050"};
  // A 30% tint gives #797979 (4.35:1). A 20% tint gives #666666 (5.74:1).
  if (bubbleColors(dim,true).fill!=="#666666") throw Error("Bubble contrast");
  if (bubbleColors({...dim,background:"#747474"},true).fill!=="#747474")
    throw Error("Use the plain theme background if even a light tint has too little contrast");
  for (const accent of ["#abc","var(--accent)",null]) {
    const t={...dim,accent};
    if (bubbleColors(t,true).fill!==dim.selected || bubbleColors(t,false).highlight!==dim.selected)
      throw Error("Unsupported accent must use theme selection");
  }
  const visible=reactionItems([{event:"a"}],"room",
    {key:"room",target:"a",emoji:"👍",enabled:true});
  if (visible[0].reactions[0].count!==1) throw Error("Missing reaction preview");
  checkMentions();
  const cli = {program:{key:"codex",name:"Codex"},title:"12345678-abcd-4321-baba-00123... | Review schedules | demo"};
  if (readableTitle(cli) !== "Review schedules" ||
      readableTitle({...cli,title:"12345678-abcd-4321-baba-0012345678ab ⠋ Working on tests | repo"}) !== "Working on tests" ||
      readableTitle({...cli,title:"12345678-abcd-4321-baba-00123…"}) ||
      readableTitle({...cli,program:{key:"claude"}}) !== cli.title ||
      conversationTitle({named:true,name:"Manual"},cli) !== "Manual" ||
      conversationTitle({named:false,name:"1"},cli) !== "Review schedules")
    throw Error("Tab, agent and sidebar titles should agree");
  for (const [server,mark] of [["matrix.org","matrix"],["cornball.ai","cornball"],["unknown",null]]) {
    if (serverMark({server,source:"Matrix"}) !== mark ||
        serverMark({server,source:"Bot"}) || serverMark({server,source:"Signal"}))
      throw Error("Wrong account or bridge mark");
  }
  const symbols = ["👍","❤️","😂","😮","😢","🙏","🎉","👎","🇲🇽","👨‍👩‍👧‍👦","🧑🏽‍💻","🏳️‍🌈"];
  for (const glyph of symbols) {
    const parts = splitEmoji("hi " + glyph + "!");
    if (glyphIndex(glyph) === undefined || parts?.length !== 3 || parts[1].glyph !== glyph)
      throw Error("Lost emoji sequence " + glyph);
  }
  if (splitEmoji("1+2=3, © 2026") || splitEmoji("❤\uFE0E") || splitEmoji("👍".repeat(1000)))
    throw Error("Unbounded or unwanted emoji expansion");
  const codeParts=chatBlocks("One\n~~~~rust\n  fn run() {}\n~~~\n~~~~\nTwo\n\x60\x60\x60js\r\nok();\r\n\x60\x60\x60");
  if (codeParts.length!==4 || codeParts[1].code!=="  fn run() {}\n~~~\n" ||
      codeParts[3].code!=="ok();\r\n" || chatBlocks("~~~\nx")[0].code!=="x")
    throw Error("Code copy must preserve each separate block");
  const sizes=Array(400).fill(90);
  if (windowStart(sizes,0,750,20)!==0 || windowStart(sizes,35250,750,20)!==380 ||
      windowStart(sizes,9000,750,20)!==94) throw Error("History window misses viewport");
  if (replyHeading({topic:true,mine:true}) !== "Thread · You" ||
      replyHeading({topic:true}) !== "Thread" || replyHeading({display:"Lee"}) !== "Lee")
    throw Error("Thread topic and quoted reply labels");
  const question = {mine:true, text:"Which date?"};
  const earlier = {missingTopic:true, topic:true, text:"Earlier message"};
  const quote = {missingTopic:true, text:"Tuesday", sender:"Lee"};
  if (replyHeading(replyPreview(earlier, question)) !== "Thread · You" ||
      replyPreview(earlier, question).text !== question.text ||
      replyPreview(quote, question).text !== quote.text ||
      replyPreview(quote, question).subject !== question.text ||
      replyPreview(earlier) !== earlier || replyPreview({},question).text)
    throw Error("Earlier topics must preserve the actual quote");
  if (matrixLink("!a:example.org","$b/c")!=="https://matrix.to/#/!a%3Aexample.org/%24b%2Fc")
    throw Error("Event link escaping");
  const sample = "## Header\n**Hello** 👋🏾\n\n- First\n- Second\n\n" +
    "\x60\x60\x60sh\nprintf '👍 **ok**'\n\x60\x60\x60";
  const blocks = messageBlocks(sample);
  if (blocks.length !== 3 || !blocks[1].inline || blocks[1].text !== "**Hello** 👋🏾" ||
      !blocks[2].text.includes("printf '👍 **ok**'") || blocks[2].inline)
    throw Error("Damaged Markdown structure");
  if (!isRich("[site](https://example.org)") || !isRich("a **bold** word") ||
      !isRich("_italic_") || !isRich(" __bold__!") || isRich("call _private_fn then") ||
      isRich("price $9.99") || isRich("use my_variable_name"))
    throw Error("Markdown detection");
  if (markdownSource("![photo](https://example.org/1)") !== "\\![photo](https://example.org/1)")
    throw Error("Remote image enabled");
  const code = "\x60\x60\x60rs\nlet v = vec![1,2];\n\x60\x60\x60";
  if (markdownSource(code) !== code) throw Error("Modified a fenced sample");
  const formatted = "*This is a TEST*\n**asdf**";
  for (const newline of ["\n", "\r\n", "\r"]) {
    const source = formatted.replace("\n", newline);
    if (markdownSource(source) !== "*This is a TEST*  \n**asdf**")
      throw Error("Formatted chat lines collapsed");
  }
  const breaks = "**A**  \nB\\\nC\n\nD\n\n    verbatim\n    lines";
  if (markdownSource(breaks) !== breaks) throw Error("Changed an explicit break or code");
  const mixed = "**First**\nsecond\n\n" + code + "\n\nthird\n*fourth*";
  if (markdownSource(mixed) !== "**First**  \nsecond\n\n" + code + "\n\nthird  \n*fourth*")
    throw Error("Line breaks around a fenced sample");
}

function verifyOrder() {
  const posted = [], closed = [];
  const notice = new MatrixNotice();
  const shown = [];
  const request = (verification, incoming, visible) =>
    notice.verification({verification, incoming, verifySlot:"b"}, visible, slot=>shown.push(slot));
  request(null, false);
  request("outgoing", false);
  request("first", true, {slot:"a",at:Date.now()});
  if (shown.length) throw Error("Opened over a verification or on a reminder");
  request("first", true);
  request("first", true);
  request("comparing", false);
  request("second", true, {slot:"b",at:Date.now()});
  request("second", true);
  request("third", true, {slot:"a",at:Date.now()-5000});
  if (shown.join() !== "b,b") throw Error("Wrong verification dialog count or account");
  const poll = (unread, activity) =>
    notice.update({ unread, activity }, n => "msg-" + posted.push(n.body), id => closed.push(id));
  const first = {"unread-a":[1,0,{unread:1}], "unread-invites":[2,0,{unread:1}]};
  poll(1, first);
  poll(1, first);
  // One room was read on a phone as a new one arrived in another room.
  poll(1, {"unread-b":[3,0,{unread:1}]});
  notice.expires = 0;
  poll(0, {"unread-invites":[2,0,{unread:1}]});
  poll(0, {});
  if (posted.length !== 2 || closed.join() !== "msg-1,msg-2")
    throw Error("Matrix read cleared the wrong notification or lost a newer one");
  const rows = ["no-clock","local","dm","worker/local","other","last"].map(id=>({id}));
  rows[0].active = true;
  const reports = [{space:"local",since:50}, {space:"worker/local",since:70},
    {space:"worker/local",since:20}];
  const latest = withReports({}, reports);
  if (withReports(latest, []) !== latest || withReports(latest, reports) !== latest ||
      latest["worker/local"] !== 70) throw Error("Lost state after agent exit");
  const check = (expected, matrix, observed = {}) => {
    const got = sidebarRows(rows, reports, [], matrix, withReports(observed, reports), {}, false).map(row=>row.id).join(" ");
    if (got !== expected) throw Error("Unexpected Space order " + got);
    if (!rows[0].active || rows[0].id !== "no-clock") throw Error("Mutated Space list");
  };
  check("worker/local local no-clock dm other last", {});
  check("dm worker/local local no-clock other last", {dm:[80,0], local:[35,900]});
  check("local worker/local other dm no-clock last", {dm:[55,1],other:[55,2]}, {local:90});
  check("other worker/local dm local no-clock last", {dm:[60,100],other:[71,0]}, {dm:30});
  check("worker/local local dm no-clock other last", {dm:[50,0]});
}

function verifyTerminalSpaces() {
  const rows=[{id:"local", tabs:[{id:"a"}]}, {id:"other",tabs:[{id:"b"}]},
    {id:"box/local",machine:"box",tabs:[{id:"box/a"}]}, {id:"room",tabs:[{id:"r"}]}];
  const panes=[{tab:"a",terminal:"t1"},{tab:"a",terminal:"t2"},
    {tab:"box/a",terminal:"box/t1"},{tab:"r",mod:"cerebro-direct",pane:"chat"},
    {tab:"r",terminal:"t3"}];
  const sessions=[{address:"t1",created_ms:50},{address:"t2",created_ms:60},
    {address:"box/t1",created_ms:70},{address:"t3",created_ms:95}];
  const starts=withReports({},terminalReports(rows,panes,sessions,100));
  const closed=terminalReports(rows,panes,sessions.filter(t=>t.address!=="t2"),100);
  if (withReports(starts,closed)!==starts || starts.room || starts.local!==60)
    throw Error("Closing a shell reset recency or bumped a Matrix room");
  const adopted=sidebarRows([{id:"local",tabs:[{id:"adopt:tb:t1"}]}],[],[],{},starts,{},
    false,{},{},{scripts:{"adopt:tb:t1":45},now:100});
  if (adopted[0].recentScript) throw Error("Inherited editor activity from an old terminal");
  for (const conversations of [false,true]) {
    const list=(scripts,now=100,unread=0) => sidebarRows(rows,[],panes,
      {room:[80,0,{unread}]},starts,{},conversations,{},{},{scripts,now});
    const order=items=>items.map(w=>w.id).join(" ");
    if (order(list({}))!=="room box/local local other" || list({})[2].time!==60)
      throw Error("Wrong terminal creation time or mixed machines");
    const scripts={"box/a":90,a:200,missing:97};
    const saved=list(scripts);
    if (order(saved)!=="box/local room local other" || !saved[0].recentScript ||
        saved[0].unread || saved[0].busy || saved[0].time!==90)
      throw Error("Script save should move only its Space");
    const sections=spaceSections(list(scripts,100,1),false,{},false,conversations);
    if (sections[0].id!=="unread" || sections[1].id!=="working" ||
        sections[1].members[0].id!=="box/local")
      throw Error("Editor activity lost or took unread priority");
    const later=list({"box/a":90},300090);
    if (later[0].recentScript || later[0].time!==90)
      throw Error("Keep the saved time after the Active interval ends");
  }
}

function verifySections() {
  verifyTerminalSpaces();
  // Date recovery can update an already-read room without a tab activation
  // or a badge. Both sidebar modes must reorder it on the next update.
  const groups = ["old","bridge"].map(id => ({id, name:id, tabs:[{id}]}));
  const chatsByRoom = groups.map(({id}) => ({mod:"cerebro-direct",tab:id,pane:id}));
  for (const conversations of [false,true]) {
    const ordered = date => sidebarRows(groups, [], chatsByRoom, {
      old:[20,1,{tab:"old"}], bridge:[date,0,{tab:"bridge",source:"WhatsApp"}]
    }, {}, {}, conversations);
    const recovered = ordered(30);
    const closed = sidebarRows([{...groups[0],status:"done"}],[],chatsByRoom,
      {old:[40,0,{tab:"old",unread:0}]},{},{},conversations);
    if (closed[0].unread) throw Error("Space status resurrected a cleared Matrix badge");
    if (ordered(0)[0].id!=="old" || recovered[0].id!=="bridge" ||
        recovered[0].time!==30 || recovered[0].unread)
      throw Error("Recovered Matrix date did not sort a quiet room");
  }
  const w = {id:"fleet", name:"Fleet", active:true, tabs:[{id:"dm"},{id:"a",named:true,name:"Build"},{id:"b"}]};
  const agents = [
    {space:"fleet",pane:"p1",tab:"a",since:40,status:"working",address:"agent1"},
    {space:"fleet",pane:"p2",tab:"b",tab_name:"Review",since:60,status:"done",address:"agent2",pinned:true},
    {space:"remote",pane:"p3",tab:"z",since:75,status:"blocked",address:"agent3"},
    {space:"live",pane:"p4",tab:"y",since:95,status:"working",address:"agent4"}
  ];
  const panes = [{mod:"cerebro-direct",tab:"dm",pane:"chat",focused:true}];
  const rows = (individual, unread = 0, tabs = panes) => {
    const room = {unread,handle:"abc",name:"Room",tab:"dm"};
    return sidebarRows([w,{id:"remote",machine:"remote"},{id:"shell"},{id:"live"}],
      agents, tabs, {fleet:[90,1,room],"unread-abc":[90,0,room]},
      {fleet:85}, {p1:80}, individual, {shell:true});
  };
  const check = (list, flat, folded, narrow, expected, labels) => {
    const sections = spaceSections(list, flat, folded, narrow, true);
    const shown = sections.flatMap(g=>g.members).map(w=>w.key).join(" ");
    if (shown !== expected) throw Error("Unexpected shortcut order " + shown);
    if (labels && sections.map(g=>g.label + g.count).join() !== labels)
      throw Error("Wrong section labels or counts");
  };
  const grouped = "shell fleet live remote";
  const labels = "Pinned1,Unread1,Active1,Conversations1";
  const chats = rows(true,2);
  check(chats,false,{},false,"shell room-dm agent-p2 agent-p4 agent-p1 agent-p3",
    "Pinned1,Unread2,Active2,Conversations1");
  const review = chats.find(r=>r.pane === "p2");
  if (review.name !== "Review" || review.detail !== "Fleet" ||
      chats.find(r=>r.pane === "p1").name !== "Build" ||
      chats.filter(r=>r.active).length !== 1 || !chats.find(r=>r.active).room)
    throw Error("Conversation name, Space subtitle or focus lost");
  check(rows(true),true,{},false,"agent-p4 room-dm agent-p1 agent-p3 agent-p2 shell");
  {
    const list = rows(false);
    const fleet = list.find(r => r.id === w.id);
    if (!fleet.busy || !fleet.pinned || !fleet.active || fleet.unread !== 1 ||
        fleet.pane !== "p2" || fleet.address !== "agent2" || fleet.time !== 60)
      throw Error("Unseen final lost to working or pinned tab");
    check(list,false,{},false,grouped,labels);
    check(list,false,{working:true},false,"shell fleet remote",labels);
    check(list,false,{unread:true},false,"shell live remote",labels);
    check(list,false,{pinned:true,chats:true},true,grouped,labels);
    check(list,true,{},false,"live remote fleet shell");
    const mixed = rows(false,2);
    check(mixed,false,{},false,grouped,labels);
    const dm = mixed.find(r => r.id === w.id);
    if (dm.pane !== "chat" || dm.unread !== 3 || dm.kind !== "room")
      throw Error("Wrong unread destination or count");
    check(rows(false,2,[]),false,{},false,"shell unread-abc fleet live remote",
      "Pinned1,Unread2,Active1,Conversations1");
    const hidden = spaceSections(list,false,{chats:true},false,true).at(-1);
    if (!hidden.closed || hidden.waiting !== 1) throw Error("Lost folded attention count");
  }
  agents[1].status = "idle"; agents[1].pinned = false;
  check(rows(false),false,{},false,"shell live fleet remote","Pinned1,Active2,Conversations1");
  check(rows(false,1),false,{},false,grouped,labels);
  if (rows(false).find(r => r.id === "fleet").pane !== "p1")
    throw Error("Read final failed to yield to active sibling");
}

function verifyTools(view) {
  const tool = (callId, extra = {}) => ({tool:true, sender:"agent", callId, ...extra});
  const calls = [tool("read"), tool("run", {status:"failed"})];
  const [pair] = transcriptRows(calls, "a");
  if (pair.calls.length !== 2 || pair.failed !== 1) throw Error("Wrong call grouping");
  const group = "group-" + pair.key;
  view.tools.toggle(group);
  view.tools.toggle(pair.calls[0].key);
  const growing = [...calls,tool("write", {status:"running"})];
  const [updated] = transcriptRows(growing, "a");
  if (!view.tools.open.has("group-" + updated.key) || !view.tools.open.has(updated.calls[0].key)
      || updated.running !== 1 || updated.calls.length !== 3) throw Error("Expansion lost on append");
  if (view.tools.open.has("group-" + transcriptRows(growing,"b")[0].key))
    throw Error("Expansion leaked between threads");
  const burst = Array.from({length:35}, (_,i)=>tool(String(i)));
  const answer = {text:"Only answer", bot:true};
  const result = transcriptRows([...burst,answer,tool("single")], "a");
  if (result.length !== 3 || result[0].calls.length !== 35 ||
      result[1].item !== answer || result[2].calls.length !== 1) throw Error("Lost turn boundary");
  const t = new Date(2026,11,17,10,0).getTime();
  const base = tool("1", {time:t, event:"$1", turn:"a"});
  const pairSize = extra => transcriptRows([base,
    tool("2", {time:t+1000, event:"$2", turn:"a", ...extra})], "room").length;
  if (pairSize({}) !== 1) throw Error("Expected a Matrix group");
  for (const extra of [{time:t+300000},{sender:"another"},{turn:"b"},{locked:true},
      {reply:{}},{reactions:[{}]},{boundary:true},{time:t+86400000}]) {
    if (pairSize(extra) !== 2) throw Error("Tool group crossed a Matrix boundary");
  }
  if (view.arriving(calls,[calls[0],tool("run",{status:"completed"})]))
    throw Error("Tool completion moved history");
}

const features = { play: true, reply: true, react: true, branch: true };
function verify(item, available, primary, more) {
  const got = messageActions(item, available);
  if (JSON.stringify(got) !== JSON.stringify({primary, more})) {
    throw Error("Unexpected message actions " + JSON.stringify(got));
  }
}

export default class ActionCheck extends View {
  checkRoomCreator() {
    const host={view:this.timeline,data:{account:"@me:example.org",slot:"slot"}};
    this.form=host.creator=new RoomCreator(host,()=>{ throw Error("Unexpected Matrix request"); });
    const cx={notify(){},spawn(){ throw Error("Unexpected form submission"); }};
    this.form.add(host.data.account,cx);
    this.form.add("@alex:example.org",cx);
    this.form.add("@alex:example.org",cx);
    if (this.form.invitees.join()!=="@alex:example.org") throw Error("Duplicate invitee or creator");
    this.form.create(cx);
    this.form.name.set_value("Countdown");
    this.form.person.set_value("Sam");
    this.form.create(cx);
    this.form.results=[{id:"@sam:example.org",name:"Sam"}];
    this.created=new RoomCreator(host,()=>{ throw Error("Unexpected second creation"); });
    this.created.room="!created:example.org";
    this.created.createdName="Countdown";
  }
  init() {
    if (providerName("Claude.EXE") !== "claude" || providerName("codex.exe") !== "codex" ||
        providerName("other.exe") !== "other.exe" || providerName("codex") !== "codex" ||
        providerName("fake-codex.exe") !== "fake-codex.exe") throw Error("Windows agent names");
    verify({asset:{kind:"image"}}, {copyImage:true}, ["More"], ["Copy image","Copy text"]);
    verify({bot:true,asset:{kind:"image"}}, {copyImage:true}, ["Copy image","More"], ["Copy text"]);
    verify({locked:true,asset:{kind:"image"}}, {copyImage:true}, [], []);
    this.timeline = new Conversation();
    this.roomView = new Conversation(true);
    const host = {view:this.roomView, data:{key:"test",items:[]}, here:()=>true};
    this.find = new RoomFind(host);
    this.find.state = {key:"test",hits:["b"],event:"b"};
    this.find.input.set_value("question");
    this.room = new RoomSettings(host,()=>{ throw Error("Unexpected room edit"); });
    this.room.pref = {key:"test",grouped:true,ready:true};
    this.audioView = new Conversation();
    this.checkRoomCreator();
    if (roomDate(0) || roomDate(9e15) || !roomDate(Date.now())) throw Error("Invalid activity date");
    const room = {label:"Film Night",room:"!one:example.org",search:["#movies:example.org","@sara:example.org"]};
    for (const q of [" #MOVIES ","film sara","!one:example","Night",""])
      if (!roomMatches(room,q)) throw Error("Missing room by alias, member or ID");
    if (roomMatches(room,"film two")) throw Error("Mismatched room");
    const club={label:"Club",room:"!Club:example.org",aliases:["#reading:example.org"],groupme:"group:123",search:["Book Club"]};
    for (const q of ["group:123", "GroupMe book", "123", "https://matrix.to/#/%23reading:example.org", "https://matrix.to/#/%21Club%3Aexample.org/$event"])
      if (!roomMatches(club,q)) throw Error("Missing bridge room");
    if (roomMatches(club,"group:12") || roomMatches(club,"https://matrix.to/#/!club:example.org") ||
        roomMatches(club,"https://matrix.to/#/%zz") ||
        !roomMatches({inviter:"@person:example.org"},"person")) throw Error("Room lookup");
    verifyBody();
    const document = {id:"pdf", kind:"file", name:"Sample.PDF", bytes:4096, auto:false};
    if (fileLabel(document) !== "PDF  ·  4 KiB" ||
        fileLabel({name:"Notes.txt"}) !== "File") throw Error("Document metadata");
    const files = new Media(() => { throw Error("Document fetched before clicking"); }, () => {});
    files.reconcile([{asset:document}], null);
    if (files.states.size) throw Error("Unrequested document download");
    const audio = {id:"episode",kind:"audio",name:"Episode.mp3",auto:false};
    if (trackHeights([],245).some(h=>h!==5) ||
        trackHeights([0,1024,512,0],10).join()!=="32,18" ||
        trackSeek({bounds:{width:200},local_position:{x:100}})!=="seek:500" ||
        trackSeek({bounds:{width:100},local_position:{x:110}})!=="seek:1000" ||
        trackSeek({})!==null) throw Error("Audio track geometry");
    const player = new Media(null,null), audioRequests = [];
    player.request = (id,action) => audioRequests.push(action);
    const episode = [{event:"$episode",asset:audio}];
    const cx = {notify(){}};
    player.reconcile(episode,cx);
    player.visible(new Map([["$episode",0]]),cx);
    player.downloadAudio(audio.id,cx);
    if (player.active || audioRequests.join()!=="save-audio")
      throw Error("Audio download started playback");
    player.states.set(audio.id,{saved:audio.name,duration:3281});
    player.start(audio,cx);
    player.reconcile(episode,cx);
    player.tick(true,cx,new Map([["$episode",0]]));
    if (player.active!==audio.id || audioRequests.join()!=="save-audio,load-media,poll-media")
      throw Error("Lost playback on refresh or after saving");
    player.stop({spawn(){},notify(){}});
    if (player.states.get(audio.id)?.saved !== audio.name ||
        player.states.get(audio.id)?.duration !== 3281)
      throw Error("Stop lost the saved recording or duration");
    const gif = {id:"gif",kind:"animation",auto:true};
    const clips = new Media(null,null), requests = [];
    clips.request = (id,action) => requests.push(action);
    clips.reconcile([{event:"$clip",asset:gif}],cx);
    const clipRows = new Map([["$clip",0]]);
    clips.visible(new Map(),cx);
    if (requests.length) throw Error("Offscreen preview");
    clips.visible(clipRows,cx);
    if (clips.active || requests.join()!=="load-media") throw Error("Unexpected autoplay");
    clips.states.set(gif.id,{frame:"still.jpg",ratio:0.5});
    clips.playAnimation(gif,cx);
    clips.playAnimation(gif,cx);
    if (clips.active!==gif.id || requests.join()!=="load-media,play-animation" ||
        clips.states.get(gif.id).frame!=="still.jpg") throw Error("Lost animation preview");
    clips.stop({spawn(){},notify(){}});
    if (clips.active || clips.states.has(gif.id)) throw Error("Stale animation after close");
    const draft = "👋 :joy:";
    if (shortcodeAt(draft, {start:draft.length, end:draft.length})?.glyph !== "😂" ||
        searchEmoji("thumbsup")[0]?.glyph !== "👍") throw Error("Emoji search or replacement");
    const id = "aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa";
    const rows = ["• Messages to be submitted after next tool call", "  ↳ Next", "› ", id + " · demo"];
    if (pendingInputs(rows, id)[0]?.messages[0] !== "Next" ||
        pendingInputs(rows, "different").length) throw Error("Codex pending inputs");
    const joins=sidebarRows([],[],[],{"unread-one":[92,0,{handle:"one",name:"Club",joined:true,unread:0}]},{},{},false);
    if (joins.length!==1 || joins[0].pending!=="one" || joins[0].unread) throw Error("Missing quiet join");
    verifyOrder();
    verifySections();
    const group = {mine:true,others:["Alex","Jamie"],count:3};
    if (reactionTooltip(group,true) !== "You\nAlex\nJamie\nRemove your reaction" ||
        reactionTooltip(group,false) !== "You\nAlex\nJamie" ||
        reactionTooltip({others:["Alex"],count:1},true) !== "Alex\nReact · Visible to Matrix servers" ||
        reactionTooltip({mine:true,others:[],count:1},false) !== "You" ||
        reactionTooltip({others:["Alex"],count:4},false) !== "Alex\nand 3 more" ||
        reactionTooltip({count:2},false) !== "2 reactions")
      throw Error("Reaction tooltip missed members or offered an unavailable action");
    for (const ratio of [9/16,144/176,16/9]) {
      const small = videoWidth(444,565,ratio,false);
      const large = videoWidth(840,565,ratio,true);
      if (large < small || large*ratio + 155 > 565) throw Error("Video controls clipped");
    }
    const visible = new Media(null,null), requested = [];
    visible.start = a => { requested.push(a.id); visible.states.set(a.id,{}); };
    visible.reconcile(Array.from({length:40},(_,i)=>({event:i,asset:{id:i,auto:true}})));
    visible.visible(new Map([[39,1]]));
    visible.visible(new Map([[0,1],[39,2]]));
    if (requested.join(",") !== "39,0") throw Error("Offscreen or repeated preview");
    const view = new Conversation();
    verifyTools(view);
    const original = view.scroll;
    view.scroll = {content_size:()=>({height:600}), viewport_size:()=>({height:300}),
      offset:()=>({y:100})};
    if (view.arriving(["one"],["one","two"]) || !view.waiting) throw Error("Lost reading position");
    view.scroll.offset = () => ({y:299});
    if (!view.arriving(["one"],["one","two"]) || view.waiting) throw Error("Lost live follow");
    view.paneWidth = 1440;
    if (view.width() <= 900) throw Error("Chat still capped at narrow width");
    view.paneWidth = 600;
    if (view.width() > 450) throw Error("No room for controls");
    if (view.atTop()) throw Error("Paged at bottom");
    view.scroll.offset = () => ({y:0});
    if (!view.atTop() || view.atTop()) throw Error("Page once on reaching the top");
    view.armed = false;
    view.scrolled();
    if (view.pageStep({more:true})!==1 || view.pageStep({more:true})!==0)
      throw Error("A quick wheel to the top must page once without a prior poll");
    view.scroll.offset = () => ({y:300});
    if (view.pageStep({more:true,newer:true})) throw Error("Unexpected automatic jump to latest");
    view.scrolled();
    if (view.pageStep({newer:true})!==-1 || view.pageStep({newer:true}))
      throw Error("Missing return through newer history");
    view.scroll.offset = () => ({y:0});
    if (view.pageStep({more:true,full:true})!==1) throw Error("Scrollbar stopped at five pages");
    view.scroll.content_size = () => ({height:300});
    if (view.pageStep({more:true})!==1 || view.pageStep({more:false}))
      throw Error("Short histories should fill the viewport");
    if (view.pageStep({more:true,full:true})) throw Error("Dropped recent messages in a short history");
    if (view.pageStep({more:true},false)) throw Error("Complete thread loaded older room pages");
    view.scrolled();
    if (view.pageStep({more:true},false)!==1) throw Error("Cannot scroll a short thread");
    view.scrolled();
    if (view.pageStep({more:true,full:true})!==1) throw Error("Cannot scroll a short history");
    view.scroll = original;
    const human = {sender:"relay", event:"$one"};
    const bot = {sender:"relay", event:"$two", bot:true};
    verify({...human,mine:true}, {edit:true}, ["More"], ["Edit","Copy","Copy event ID"]);
    verify(human, {edit:true}, ["More"], ["Copy","Copy event ID"]);
    verify(human, features, ["React","Reply","More"], ["Branch","Copy","Copy event ID"]);
    verify(bot, {silence:true}, ["Copy","Silence","More"], ["Copy event ID"]);
    verify(bot, features, ["Copy","Play","More"], ["Branch","Reply","Copy event ID"]);
    verify(bot, {react:true,reply:true}, ["Copy","More"], ["Reply","Copy event ID"]);
    verify({mine:true}, {}, ["More"], ["Copy"]);
    verify({bot:true}, {}, ["Copy"], []);
    verify({bot:true, clipped:true}, {}, ["Copy excerpt"], []);
    verify(human, {room:"!test:example.org"}, ["More"],
      ["Copy","Copy link","Copy room ID","Copy event ID","Copy user ID"]);
    verify({...human,thread:"$root"}, {room:"!test:example.org"}, ["More"],
      ["Copy","Copy link","Copy room ID","Copy thread link","Copy event ID","Copy user ID"]);
    verify(human, {}, ["More"], ["Copy","Copy event ID"]);
    verify({locked:true}, features, [], []);
    verify({tool:true}, features, [], []);
  }
  render() {
    // Exercise the native render budget, including full-size Matrix and agent rows.
    const long = part => part.repeat(Math.ceil(6000 / part.length)).slice(0, 6000);
    const samples = [long(" _private_fn"), long("["), long(" _a"), long("ordinary prose ")];
    const portraits = [];
    const items = Array.from({length:20}, (_, i) => ({
      text: samples[i % samples.length], sender:i<2 ? "Sam" : "Lee",
      time:1000+i, mine:i===19, event:"event-" + i
    }));
    const t = theme();
    const capabilities = () => ({member:()=>{},avatar:name => {
      portraits.push(name);
      return senderAvatar(name, name==="Sam" ? "aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa.png" : null, t);
    }});
    const history = this.timeline.history(t, {items, scope:"long-messages",
      showSenders:true, capabilities});
    if (portraits.join()!=="Sam,Lee") throw Error("Expected one photo per incoming group");
    const media = new Media(null,null);
    media.active = "current";
    media.states.set("current",{time:31,duration:90,paused:true});
    media.states.set("missing",{error:"Playback unavailable"});
    const clips = ["outgoing","current","missing",...Array.from({length:17},(_,i)=>"clip-"+i)];
    const notes = clips.map((id,i)=>({
      event:id, mine:i===0, time:1000, sender:"Test", text:"Recording.ogg",
      asset:{id,kind:"audio",name:"Recording.ogg",
        audio:{duration:3281,waveform:i ? [10,530,199,890,100] : []}}
    }));
    const audioChat = this.audioView.history(t,{items:notes,scope:"audio",
      capabilities:item=>({attachment:(w,style)=>media.render(item.asset,t,w,450,style)})});
    const data={room:"!group:example.org",key:"current"};
    const host={view:this.timeline,data,here:()=>true};
    const card=host.member=new MemberCard(host,null,data,{display:"Lee",sender:"@lee:example.org"});
    if (!card.current()) throw Error("Missing member card");
    card.result({confirm:true});
    if (!card.confirm) throw Error("Missing Matrix chat confirmation");
    card.result({bot:"@groupmebot:example.org",command:"!gm pm 42"});
    if (card.confirm || card.bridge?.command !== "!gm pm 42") throw Error("GroupMe chat action");
    data.key="other";
    if (card.current()) throw Error("Stale member card");
    const remote = {file:"call-00000000-0000-0000-0000-000000000001.jpg",width:288,height:512};
    const local = {file:"call-00000000-0000-0000-0000-000000000002.jpg",width:160,height:90};
    const grouped = groupReplies([
      {event:"a",text:"Question",sender:"Sam"}, {event:"c",text:"Unrelated",sender:"Lee"},
      {event:"b",text:"Answer",sender:"Lee",thread:"a",reply:{event:"a",topic:true,text:"Question"}}
    ]);
    if (grouped.items.map(i=>i.event).join("") !== "ac") throw Error("Thread preview order");
    const testRoom = {key:"test",title:"Test",room:"!test:example.org",details:{},more:true};
    let previewed = false;
    const threads={summaries:grouped.summaries,preview:(_,rows)=>{
      previewed = rows[0]?.event==="b";
      return div().child("1 reply");
    }};
    const groupedChat = this.roomView.render(t,{items:grouped.items,threads,scope:"test",title:"Test",
      subtitle:"DM",actions:[],findBar:this.find.render(t,testRoom),found:"a"});
    if (!previewed || !this.roomView.eventRows.has("a") || this.roomView.eventRows.has("b"))
      throw Error("Thread preview missing or repeated");
    return div().child(callPictures({remote,local},268,t))
      .child(groupedChat).child(this.room.render(t,testRoom,div()))
      .child(history).child(card.render(t)).child(this.form.render(t))
      .child(this.created.render(t)).child(audioChat);
  }
}
