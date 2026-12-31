// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { theme } from "herdr";
import Settings from "./matrix.js";

// Exercise account selection and both states of the device page without
// making a verification request or touching a signed-in profile.
export default class VerificationCheck extends Settings {
  init(_,cx) {
    this.section="matrix";
    this.openMatrix(cx);
    const page=this.matrix;
    const a={id:"a",user:"@a:one.invalid",server:"one.invalid",status:"Connected",trusted:true};
    const b={id:"b",user:"@b:two.invalid",server:"two.invalid",status:"Connected",trusted:false};
    page.data={active:a.id,accounts:[a,b]};
    page.checkDevice=()=>{};
    page.afterLogin("missing",cx);
    if (page.page!=="accounts") throw Error("Opened a missing account");
    page.afterLogin(b.id,cx);
    if (page.deviceSlot!==b.id || page.page!=="devices") throw Error("Wrong sign-in target");
    page.device={slot:b.id,user:b.user,localDevice:"DESKTOP",trusted:false};
    page.afterLogin(a.id,cx);
    if (page.deviceSlot!==b.id) throw Error("Switched a verification in progress");
  }
  render() {
    this.matrix.accounts(theme());
    const device=this.matrix.device;
    this.matrix.device=null;
    this.matrix.deviceError="Sync failed";
    this.matrix.content(theme());
    this.matrix.deviceError="";
    this.matrix.device=device;
    this.matrix.device.verification=null;
    this.matrix.content(theme());
    this.matrix.device.verification={phase:"done",token:"fixture"};
    this.matrix.signatureWait={token:"fixture",since:Date.now()-16000};
    this.matrix.content(theme());
    this.matrix.device.trusted=null;
    this.matrix.content(theme());
    this.matrix.device.trusted=false;
    this.matrix.device.verification={phase:"request",device:"OTHER",token:"fixture"};
    return this.matrix.content(theme());
  }
}
