// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { theme } from "herdr";
import Direct from "./direct.js";
import { imageSize, PictureView } from "./media.js";
import { helperPath, imageClipboard, sameProfile } from "./desktop.js";
import { canReply, useGalleryHelper } from "./modes.js";

function checkImageViewer(cx) {
  if (!imageClipboard("linux") || imageClipboard("macos") || imageClipboard("windows"))
    throw Error("Only offer Copy image on a desktop with clipboard support");
  const root="C:/Herdr profile";
  if (!sameProfile(root,"c:\\Herdr profile\\","windows") ||
      sameProfile(root,"C:/Other","windows") || sameProfile(null,root,"windows") ||
      sameProfile("/Profile","/profile","macos") || sameProfile("/Profile","/profile","linux"))
    throw Error("Wrong profile comparison for this desktop");
  if (helperPath(false,"windows",root)!==root+"/private-room/helper.exe" ||
      helperPath(true,"windows",root)!==root+"/mods/cerebro-agent/reader.exe" ||
      helperPath(false,"macos","/test")!=="/test/private-room/helper" ||
      helperPath(true,"linux","/test")!=="/test/mods/cerebro-agent/reader")
    throw Error("Wrong helper for this desktop or profile");
  const pic={w:1600,h:800,file:"00112233-4455-6677-8899-aabbccddeeff.png"};
  const size={width:1200,height:700};
  const fit=imageSize(pic,size);
  const tall=imageSize({...pic,w:800,h:1600},size,2);
  const tiny=imageSize({...pic,w:8,h:10},size);
  if (fit.w!==1200 || fit.h!==600 || tall.w!==175 || tall.h!==350 || tiny.w!==16)
    throw Error("Viewer must fit the stage and respect zoom and aspect ratio");
  const props={overlay:"test",photo:{picture:pic}};
  const local={focus_handle:()=>cx.focus_handle(),timer:{after(){}}};
  const views=[];
  for (const menu of [false,true]) {
    const viewer=new PictureView({...props,menu},()=>{throw Error("Unexpected call");},local);
    if (viewer.pic!==pic) throw Error("Missed viewer image");
    viewer.size=size;
    views.push(viewer);
  }
  const invalid=new PictureView({photo:{picture:{...pic,file:"../other.png"}}},null,local);
  if (invalid.pic || !invalid.status) throw Error("Untrusted image path");
  return views;
}

function checkComposeShortcut() {
  let count=0;
  const input={focus:()=>count++};
  const win={active:true,visible:true};
  const room={place:["s","chat"],here:()=>true,roomSettings:{},find:{},
    data:{items:[],compose:true},visibleInput:input};
  const request=()=>({tab:"chat",until:Date.now()+1500});
  const focus=(r,w=win)=>Direct.prototype.focusComposer.call(r,w);
  const cold={...room,composeRequest:request(),place:null,data:{},visibleInput:undefined};
  focus(cold);
  if (count || !cold.composeRequest) throw Error("Lost shortcut before first render");
  cold.place=room.place;
  focus(cold);
  if (count || !cold.composeRequest) throw Error("Lost shortcut before the room loaded");
  Object.assign(cold,room);
  focus(cold);
  focus(cold);
  if (count!==1 || cold.composeRequest) throw Error("Expected one focus after room open");
  for (const change of [{place:["s","other"]},{here:()=>false},{overlay:"picker"},
      {find:{state:{}}},{roomSettings:{key:"room"}},{member:{}},{reactTo:{}},
      {tools:{pickingFor:{}}},{dial:{}},{data:{items:[],compose:false}},{visibleInput:null},
      {composeRequest:{tab:"chat",until:0}}]) {
    const blocked={...room,composeRequest:request(),...change};
    focus(blocked);
    if (blocked.composeRequest) throw Error("Competing control left a pending shortcut");
  }
  focus({...room,composeRequest:request()},{active:false});
  focus({...room,composeRequest:request()},{...win,visible:false});
  if (count!==1) throw Error("Shortcut redirected input away from the selected room");
}

function checkReadVisibility() {
  const view={scroll:{viewport_size:()=>({height:400})},away:()=>false};
  const data={rev:"current",items:[{event:"$a"}]};
  const room={data,roomView:view,roomSettings:{},find:{},here:()=>true};
  const read=(change={},win={active:true,visible:true}) =>
    Direct.prototype.readableRevision.call({...room,...change},win);
  if (read()!=="current" || read({}, {active:false}) || read({}, {active:true,visible:false}))
    throw Error("Only the active visible window may acknowledge a room");
  for (const change of [{here:()=>false},{pending:true},{find:{state:{}}},{thread:"$a"},
      {data:{...data,newer:true}},{data:{...data,items:[]}},{roomSettings:{key:"info"}},
      {member:{}},{listOpen:true},{captionPanel:true},{roomView:{...view,waiting:true}},
      {roomView:{...view,away:()=>true}},{roomView:{...view,scroll:{viewport_size:()=>({height:0})}}}])
    if (read(change)) throw Error("Read acknowledged without the latest messages in view");
}

// Render the real room in a check-only profile. No helper or device access.
export default class CallCheck extends Direct {
  shown() { return true; }
  init(p,cx) {
    super.init(p,cx);
    if (canReply("windows") || !canReply("macos")) throw Error("Standalone chat permissions");
    useGalleryHelper();
    if (!canReply("windows")) throw Error("Missing Windows add-on composer");
    checkReadVisibility();
    this.viewers=checkImageViewer(cx);
    checkComposeShortcut();
    this.width=1000;
    const transcript=[
      {side:"caller",text:"Is the train on time?",final:true},
      {side:"reply",text:"It arrives at five.",final:true}
    ];
    this.data={key:"demo",peer:"@bot:example.org",encrypted:true,title:"Assistant",
      items:[{event:"$a",text:"Voice call",transcript,sender:"@bot:example.org",mine:false}],
      call:{phase:"start",canShareCamera:true}};
  }
  render(cx) {
    const seen={count:4,people:[{id:"@ada:test",name:"Ada"},{id:"@lee:test",name:"Lee"}]};
    const row={event:"$test",mine:true,text:"Sample",time:1000};
    const data={readers:{"$test":seen}};
    if (!this.readers?.(row,data,theme()) || this.readers({...row,locked:true},data,theme()) ||
        this.readers(row,{},theme())) throw Error("Missing or misplaced receipt avatars");
    if (!this.readers(row,{readers:{"$test":{count:2,people:[]}}},theme()))
      throw Error("Missing reader count after the profile cap");
    this.roomView.history(theme(),{scope:"sample",items:[row],
      capabilities:item=>({readers:this.readers(item,data,theme())})});
    for (const viewer of this.viewers) viewer.render(theme(),1);
    this.data.call={phase:"start",canShareCamera:true};
    this.dial={key:"demo",phase:"start",video:true};
    if (this.audioActions(theme(),this.data).length!==1) throw Error("Missing confirmation");
    super.render(cx);
    this.dial=null;
    this.record={key:"demo",event:"$a"};
    super.render(cx);
    if (!this.captionPanel || this.captionId!=="$a") throw Error("Lost archive");
    this.record=null;
    this.data.call={phase:"here",session:"test-call",sequence:3,captions:[
      ...this.data.items[0].transcript,{side:"caller",text:"Which platform",final:false}
    ]};
    const view=super.render(cx);
    if (!this.captionPanel || this.captionId!=="test-call") throw Error("Lost live captions");
    return view;
  }
}
