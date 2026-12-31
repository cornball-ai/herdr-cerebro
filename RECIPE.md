<!--
SPDX-FileCopyrightText: 2026-Present cornball.ai
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Cerebro

Matrix rooms appear alongside agent conversations in the Herdr sidebar.
Select a room to chat or switch an agent between Terminal and Chat.

![Cerebro with a sample Matrix room](preview.png)

## What you see

The left column starts at 312 px. A 46 px search bar sits above conversations
and a collapsible Agents list. A 32 px footer contains the machine and settings.
The right column has a 46 px tab strip, the 39 px conversation controls and the
active pane. The terminal, files and changes panels keep Herdr's appearance.
Use the current theme's text, background and accent colors. Distinguish sent
bubbles with a tint and align them right. Put the composer below the history.

## How it behaves

Show pinned items, unread messages, active work, then the other conversations.
An agent awaiting input says “Needs your reply”. Working agents say “Working…”.
A finished reply stays unread until viewed. Idle rows use their last activity.
Click the list header to group by Space or conversation. Click a row to go there.
Ctrl+1 through Ctrl+9 follow the visible order. Hover a message for its actions.
Ctrl+F opens room search. Ctrl+Shift+Space switches the selected agent view.

## Built from

Start with Herdr's main row. Use cerebro-tabs for search and tabs. Give
cerebro-views the recent and agents blocks and the controls above the main stack.
The stack holds the active tab with sheet-pane headers and a cerebro-agent
chat surface. Use another copy for the hidden 82 px composer dock. Keep
Herdr's files and changes blocks. Give cerebro-matrix the footer and account
dialog. Open cerebro-direct as a room picker or bind it to a room tab.

Use Herdr's spaces, focused, run and nextCommand APIs for navigation. The
views read files under appHome and use exec to run the local Rust helper.
It reads agent transcripts through Core and the observer, handles Matrix
network traffic and encryption, and launches the sandboxed media player.
Both chat views use the same renderer and composer.

## Watch out

This layout targets Herdr App 0.1.21 on Linux x86-64. Keep the five mod names
together. The installer stops if other files occupy those names. The preview
uses a synthetic room in the stock app. See the exported README for the
matching helper, desktop permissions and removal.

Copying the layout alone leaves your Matrix accounts disconnected. To enable
Matrix and Agent Chat, use the matching herdr-cerebro package. Only do this
in a trusted desktop profile. Mods can run programs and read local files.
Enabling Cerebro lets this profile access existing Cerebro Matrix sessions.
Quit other Cerebro windows without signing out first.

Close Herdr. From the unpacked package run

```sh
./cerebro --install-herdr --dry-run
./cerebro --install-herdr --backup
```

Use the same HERDR_APP_HOME as Herdr or add `--home /absolute/path`.
Keep the package in place for media and agent tools. Restart Herdr. Press
Ctrl+Shift+L until Cerebro appears. Each press cycles to the next layout.
Ctrl+F opens Matrix rooms. Ctrl+Shift+Space switches an agent between its
terminal and Chat. A terminal binding can override a layout shortcut.
Use the palette to open Matrix settings.

If installation stops partway through, run the same command again. If you
move the package, repeat the install from its new location. Upgrades remove
obsolete views only when they still match the installed copy. Removing
the layout:cerebro section from keys.json opts out of the shortcuts on
subsequent upgrades. Cerebro requires mode 700 on private-room. It leaves
existing directory permissions unchanged.

To remove the integration, close Herdr and run `./cerebro --uninstall-herdr`
with the same home. Cerebro disables the helper first. It removes matching
files, including an identical Gallery copy adopted at install. It keeps
account data and reports any edited views or shortcuts it leaves in place.
Before reinstalling, check any retained layout:cerebro shortcuts for conflicts.
Other mods in the profile can use the helper while it is installed.

## Done when

Each mod passes Herdr's check. With no matching helper, Matrix settings
shows setup instructions. With the matching helper, it shows accounts.
Switch from the main layout and back. The same terminal should keep
running. After uninstall, compare the original layout and shortcuts.

Cerebro is licensed under AGPL-3.0-or-later. The layout adapts Herdr App's
main layout with a Cerebro sidebar, tab bar and conversation stack. See
LICENSE and the license and modification notices inside the mods.

Package version 0.0.1-dev84.
