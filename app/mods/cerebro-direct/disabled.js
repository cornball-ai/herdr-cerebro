// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

import { View, div } from "gpui-kit";

export default class DisabledRoom extends View {
  render() {
    return div().p(4).child(
      "Matrix is off. Open Cerebro with Matrix to restore this room, or close the tab."
    );
  }
}
