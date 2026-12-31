<!--
SPDX-FileCopyrightText: 2026-Present cornball.ai
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Herdr Cerebro

Add Matrix rooms and Agent Chat to the Herdr App you already use.
Cerebro adds a layout to your profile. Switch back to your usual layout
whenever you like.

[Install on Linux](#before-you-start) · [Build from source](BUILD.md#build-the-linux-bundle) ·
[Rust workspace](Cargo.toml) · [Herdr layout](RECIPE.md)

**Mac and Windows testers** can [download dev84][preview] or
[build it locally](BUILD.md#build-the-add-on-on-macos-or-windows).
It includes Matrix messaging and Agent Chat for Apple Silicon and Windows x64.
These unsigned builds omit calls. The Linux instructions below use dev82.

[preview]: https://github.com/cornball-ai/herdr-cerebro/releases/tag/v0.0.1-dev84

![Cerebro in Herdr with a sample Matrix room](preview.png)

The installer adds the layout, five mods and their Rust helpers to your
existing Herdr profile. If you copied the layout from the Gallery, run
the installer to enable Matrix and Agent Chat.

## Before you start

The Linux download runs on x86-64. It needs Herdr App, Herdr Core (`hc`)
and the ALSA library (`libasound.so.2`). We tested Herdr App 0.1.21.
If you only have the terminal UI, install
[Herdr App](https://github.com/herdrdev/herdr-app#install) first.
Check that your terminal can find Core with `hc --version`.

For inline audio and video, use your distribution's `libmpv.so.2` with
ALSA support. We tested `libmpv2` 0.37 on Ubuntu 24.04. Playback also
requires seccomp and Landlock ABI 3 or newer. Chat and calls work without
libmpv. The WebRTC build supports Opus and VP8 and omits H.264, H.265 and AAC.

Use a desktop account and Herdr profile you trust. Other mods in the same
profile can run the helper and access your Matrix sessions. Run agents on
another machine or under a separate OS account.

Open Herdr App once to create its profile. Finish any calls, uploads and
sign-ins, then quit Herdr App and Cerebro. Keep Herdr Core running.

## Install 0.0.1-dev82

1. Download **herdr-cerebro-0.0.1-dev82-linux-x86_64.tar.gz** and **SHA256SUMS**
   from [Releases](https://github.com/cornball-ai/herdr-cerebro/releases/tag/v0.0.1-dev82)
   into the same folder. Open a terminal in that folder.
2. Check the download, extract it to a new directory and preview the changes.

```sh
pkg=herdr-cerebro-0.0.1-dev82-linux-x86_64.tar.gz
dest="$HOME/.local/opt/herdr-cerebro-0.0.1-dev82"
grep -F "  $pkg" SHA256SUMS | sha256sum -c - &&
  mkdir -p "$HOME/.local/opt" &&
  mkdir "$dest" &&
  tar -xzf "$pkg" -C "$dest" &&
  "$dest/herdr-cerebro/cerebro" --install-herdr --dry-run
```

3. Check that the archive says **OK** and that the preview names your
   existing Herdr profile. If it does, install the layout and save a backup
   of files the installer replaces.

```sh
"$HOME/.local/opt/herdr-cerebro-0.0.1-dev82/herdr-cerebro/cerebro" --install-herdr --backup
```

Keep the extracted directory in place. Cerebro uses its media and agent tools.
For a custom profile, set `HERDR_APP_HOME` as you do for Herdr, or append
`--home /absolute/path` to each installer command.

## Open your first room

Start **Herdr App** as usual. Press **Ctrl+Shift+L** until **Cerebro** appears.
The `cerebro` executable in the extracted folder opens a separate window
when you run it without installer options.

Open the sidebar gear and select **Matrix → Accounts**. Enter your homeserver,
choose **Continue**, check the address and sign in. If you already have a
verified device, choose **Verify with another device** and compare all seven
emoji on both screens before confirming.

Press **Ctrl+F** and choose a room. It opens in its own Space. Use
**Ctrl+Shift+L** to return to your previous layout. Your original tabs
and shortcuts should still be there. In Cerebro, select a running Claude Code
or Codex tab and press **Ctrl+Shift+Space** to switch between Terminal and
Agent Chat. A remote agent may need the two reader tools on its host.

## Preview the layout without the tools

For a working client, use the installer above. To inspect just the layout,
review the mods first. With Herdr closed, copy `layouts/cerebro.json` and
the five `mods/cerebro-*` folders into the same locations in your profile.
Merge only the `layout:cerebro` section of `keys.json`. Stop on any name
or key conflict. Keep your existing `main.json` and global shortcuts.
Start Herdr and switch layouts. Matrix settings will show setup instructions.

## Troubleshooting and removal

- **No profile found.** Start Herdr App once, quit it and check the profile
  path. The installer needs an existing `layouts/main.json`.
- **Unsafe directory.** The installer leaves permissions unchanged. A mode
  775 profile needs a private parent such as a mode 700 `~/.config`.
  Cerebro's `private-room` directory requires mode 700.
- **Herdr cannot open a room.** Check that your desktop can find your copy
  of `herdr-app` on PATH or at `~/.local/bin/herdr-app`.
- **Already extracted.** If the directory already exists, verify its version.
  Rerun the preview with the existing executable before installing again.
- **Upgrade.** Quit Herdr App and Cerebro. Repeat installation from the new
  package directory. Keep it in place after the upgrade.
- **Remove Cerebro.** Quit Herdr App and run the command below. It removes
  the helper, layout and unchanged mod files, including matching files
  copied before installation. It keeps accounts, room data and personal
  edits. If you merged the shortcuts yourself, the installer leaves your
  `layout:cerebro` section in place. Remove it manually if you no longer
  want it.

```sh
"$HOME/.local/opt/herdr-cerebro-0.0.1-dev82/herdr-cerebro/cerebro" --uninstall-herdr
```

## Source and contributions

Clone this repository to build Cerebro or submit a pull request.

```sh
git clone https://github.com/cornball-ai/herdr-cerebro.git
cd herdr-cerebro
cargo test --locked -p cerebro-core --no-default-features
```

The [build guide](BUILD.md#build-the-linux-bundle) covers Linux dependencies,
WebRTC and packaging. Start with the [Rust CLI](app/src/main.rs),
[Matrix worker](crates/cerebro-matrix/src), [Matrix client](matrix/crates/core/src),
[Agent Chat](crates/agent-chat/src) or [media player](crates/cerebro-media/src).

Edit the [mods](app/mods) and [shared UI](app/shared) under `app/`.
The [Gallery files at the repo root](BUILD.md#share-the-herdr-layout)
come from the Rust installer.

For the original dev82 release, use
[source-dev82.tar.gz][source] and the [Linux build materials][materials].
The dev82 tag predates the Rust import. Its automatic GitHub archives
contain only the Gallery files.

[source]: https://github.com/cornball-ai/herdr-cerebro/releases/download/v0.0.1-dev82/source-dev82.tar.gz
[materials]: https://github.com/cornball-ai/herdr-cerebro/releases/download/v0.0.1-dev82/cerebro-linux-materials.tar.gz

Cerebro uses [AGPL-3.0-or-later](LICENSE). See the
[third-party notices](BUILD.md#license-and-notices) for imported code.
