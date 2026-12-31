// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div } from "gpui-kit";
import { theme } from "herdr";
import { Conversation } from "./conversation.js";

// Check a full round trip separately from the 20-row render budget test.
function verifyRoomReturn(view) {
  const caption = "long caption\n".repeat(320);
  const draw = (text=caption, width=800, zoom=1, scope="test") => {
    view.paneWidth=width;
    view.history(theme(),{items:[{event:"$caption",text}], scope, zoom});
    return view.boxes?.values().next().value;
  };
  const box=draw();
  if (!box) throw Error("Long caption has no space reserved on return");
  box.height=1400;
  if (draw()?.height!==1400) throw Error("Lost long caption height after remount");
  view.scrolled();
  if (draw()?.height!==1400 || view.following || !view.intent)
    throw Error("Moving up must keep the measured height and reading position");
  for (const args of [[caption+"edit"],[caption,500],[caption,800,1.25],[caption,800,1,"other"]]) {
    draw().height=1400;
    if (draw(...args)?.height!==0) throw Error("Stale text measurement");
  }
  draw().height=1400;
  draw("short");
  if (view.boxes.size || draw()?.height!==0) throw Error("Retained a removed caption");
}

export default class RoomReturn extends View {
  init() { this.view = new Conversation(true); }
  render() {
    verifyRoomReturn(this.view);
    return div().child("Room return checked");
  }
}
