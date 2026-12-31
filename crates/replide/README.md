<!--
SPDX-FileCopyrightText: 2026-Present cornball.ai
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# replide

Edit a file above a running console in Herdr App. Press **Ctrl+Enter** to run the
current line and advance, or run the selection as a block. The editor checks
that the same process still owns the console before sending code.

## Install on Linux x86-64

Use Herdr App with Herdr Core (`hc`) on your PATH. Tested with Herdr App
0.1.21 and Core 0.1.23. Close Herdr and unpack the archive. From the
unpacked directory, run the following for the stock Herdr profile.

```sh
mods="${XDG_CONFIG_HOME:-$HOME/.config}/herdr-app/mods"
mkdir -p "$mods" && mkdir "$mods/replide" && cp -a mods/replide/. "$mods/replide/"
```

The command stops if replide is already installed. Save any changes and move
the previous folder outside `mods` before replacing it. To uninstall, quit
Herdr and move that folder out. The mod uses your current layout and shortcuts.
If you use a custom Herdr profile, use its mods directory instead. Keep the
standalone copy out of the Cerebro profile. Cerebro manages its own copy.

## Run a script

1. Start R or another interpreter in a terminal. Focus that terminal.
2. Press **Ctrl+Shift+P**, search for **replide**, and choose **Script above terminal**.
3. Type code or press **Ctrl+O** to open a file. The picker starts on the
   console's machine. Click the machine name in **Open** or **Save As** to
   browse another connected machine. The file stays on the selected machine.
   **Ctrl+Enter** always runs code on the original console. In R it skips
   full-line comments and blank lines when advancing to the next statement.
4. **Ctrl+S** saves. **Ctrl+Shift+S** saves a copy and switches to it. A dot
   marks unsaved changes. If someone else changed the file, save your copy
   under another name. Save before closing a tab, switching builds or quitting.

One editor pairs with one console per tab. Start a fresh editor after restarting
the interpreter. Select up to 16 KiB per submission. The interpreter controls
indentation and multiline input. Tabs in a selection are supported only in R.

Use UTF-8 text up to 1 MiB with consistent LF or CRLF line endings. Remote
saves require a Linux host with a shell and GNU coreutils. New remote files
are private. Use Save As for linked or read-only remote files.

The JavaScript mod uses Herdr's native editor. Its bundled Rust helper uses
`hc connect` and `hc exec`. It needs a private `XDG_RUNTIME_DIR` on the desktop.
No Cerebro install, Matrix login, agent session or remote plugin is required.

## Build from source

From the Cerebro workspace root with Rust, Cargo, jq and GNU build tools on Linux,
run these commands.

```sh
cargo test --locked -p replide
mkdir -p "$HOME/replide-build"
sh app/scripts/package-replide.sh "$HOME/replide-build"
```
