# Build and run Cerebro

Cerebro puts Matrix conversations into Herdr Spaces. Each room you open
gets its own Space with a Chat tab. Press **Ctrl+F** to find a room or
**Ctrl+T** to add a terminal to the current Space.

[Get started](#start-on-linux) · [Matrix](#matrix) · [Agent Chat](#agent-chat) ·
[User guide](app/RECIPE.md) · [Build from source](#build-the-linux-bundle)

![A sample Matrix group in a Herdr Space with replies and reactions](app/preview.png)

## Start on Linux

[Herdr App](https://github.com/herdrdev/herdr-app#install) runs on Linux,
macOS and Windows. Cerebro currently targets **Linux x86-64**. Its Rust
helper uses private Unix sockets for speech, `/proc` for process
information and X11 for image copy and paste. Packages with Matrix require the
desktop's ALSA library (`libasound.so.2`) for audio output.

The [public download](https://github.com/cornball-ai/herdr-cerebro#before-you-start)
uses your existing Herdr installation. You can also build a bundle from
source. Both packages include Matrix, Agent Chat and their Rust helpers.

| Package | Herdr App and Core |
| --- | --- |
| `herdr-cerebro` | Uses your installed `herdr-app` and `hc` from `~/.local/bin` or PATH. |
| `cerebro` | Includes both. Available as a local build. |

For `herdr-cerebro`, check that `herdr-app` and `hc` are installed.
We test against Herdr App 0.1.21. The [Herdr installer](https://github.com/herdrdev/herdr-app#install)
can install Core if needed.

Extract into a new directory to avoid mixing package files with an existing
checkout. In the folder containing the download, set `package` to
`herdr-cerebro` or `cerebro` and use your downloaded version.

```sh
package=herdr-cerebro
version=0.0.1-dev82
folder="$HOME/.local/opt/$package-$version"
mkdir -p "$HOME/.local/opt"
mkdir "$folder" &&
  tar -xzf "$package-$version-linux-x86_64.tar.gz" -C "$folder" &&
  cd "$folder/$package"
```

### Add Cerebro to your current Herdr window

With `herdr-cerebro`, start stock Herdr once to create its profile. Quit
Herdr and any other Cerebro window without signing out. Only use this on a
trusted desktop. This lets the existing profile and its mods access Agent
Chat and existing Cerebro Matrix sessions. Keep the extracted package in
place for media and agent tools. For opening rooms, Cerebro looks for
`herdr-app` on the desktop's `PATH`, then in `~/.local/bin`. If you have
multiple copies, make sure the first one it finds is the one you run.

```sh
./cerebro --install-herdr --dry-run
./cerebro --install-herdr --backup
```

Start Herdr normally. Press **Ctrl+Shift+L** until **Cerebro** appears.
Each press cycles to the next layout. Keep cycling to return to **Main**.
The installer leaves your main layout, settings, global shortcuts and
Core alone. The new shortcuts apply only in the Cerebro layout.
To open Matrix settings directly, use **Ctrl+Shift+P → Matrix settings**.

The installer uses `HERDR_APP_HOME` or the usual Herdr App config directory.
Use `--home /absolute/path` on each command for a different profile.
Herdr folders with mode 775 need an owner-only parent such as `~/.config`
with mode 700. They must belong to you and your primary group on the same
filesystem. A 775 profile under a 775 `~/.config` and a 750 home fails this
check. If you see that error, check whether `~/.config` should be private
(mode 700). If you share the profile, use the separate window below.
Cerebro refuses links, conflicting files and world-writable folders.
It requires mode 700 on `private-room` and leaves permissions unchanged.

Before upgrading or moving the package, finish active calls, uploads and
sign-ins. Quit Herdr and Cerebro, then repeat the install from the new
directory. The helper is temporarily disabled during the update.
If installation stops partway through, rerun the same command. If you remove
the `layout:cerebro` section from `keys.json`, upgrades keep it removed.

To uninstall, close Herdr and run `./cerebro --uninstall-herdr`. Cerebro
disables the helper first, then removes matching files, including any
[Gallery files](app/gallery/RECIPE.md) it adopted during installation.
It reports any modified views or shortcuts it keeps. Accounts and room
data stay on disk.

### Use a separate Cerebro window

Run `./cerebro` from either package. This launches the managed profile.
On first launch, Cerebro looks for local Herdr Core sessions. If it finds
one, choose **Create a separate Core** for an empty workspace or select a
trusted session to use its machines, Spaces and running terminals. Changes
to those Spaces and terminals appear in both apps. With no existing Core,
Cerebro starts a separate one automatically.

Both launchers use the same managed profile in `~/.config/cerebro/herdr/`.
The launcher installs the mods there and remembers your Core in `core-session`.
Your regular Herdr profile keeps its shortcuts and layout. Run `./cerebro`
each time you want Matrix and Agent Chat. Upgrades keep your Core selection.

- If you use a custom layout, press **Ctrl+Shift+L** until **Cerebro** appears.
- Click **By Space** or **By conversation** to group tabs by project or list
  each conversation separately. Unread messages and finished replies appear
  above active work across machines.
- [Sign in to Matrix](#matrix) to open a room. You can use Matrix without
  setting up an agent.

Keep your Matrix profile on a trusted desktop. Run agents on a remote machine
or under a separate OS account. Mods and processes under your desktop login
share its permissions. A separate Herdr Core session provides no isolation.

To upgrade, finish active calls, uploads and sign-ins. If you used the
experimental Script editor, save your files and close Script panes first.
Replide is on hold and both packages omit it. Quit Cerebro and run
`./cerebro` from the new package. Starting with dev30, the Matrix reader checks
the build before accepting work. When upgrading from an earlier version, allow
30 seconds for its reader to exit.

## Matrix

Open the sidebar gear and choose **Matrix → Accounts**. Enter your server,
choose **Continue**, check the server address and finish sign-in in your browser.
Use **Add account** for another server. All signed-in accounts sync together.
The room picker shows which account each room uses. **Make default** selects
the account for new rooms. Existing Spaces keep their original sender.

After sign-in, choose **Verify with another device** in Cerebro. Accept the
request on a verified device signed in to the same account. Compare all 7
emoji in order before confirming. To return later, open **Matrix → Accounts**
and choose **Verify device** or **Devices** on that account’s row.

If a message is waiting for a room key, choose **Check keys** in that room
to verify its account with a trusted device. For a password-only server, use the
[native preview sign-in](docs/native-preview.md#matrix-sign-in).

Press **Ctrl+F** to search joined rooms and invitations. Try a room name, alias,
ID or Matrix link. Accept or decline invitations here. Opening a room creates
or reuses a Herdr Space bound to that room and account.

- Choose **… → Find in room** in the room header or press **Ctrl+F** with a
  Matrix pane focused and choose **Find in room**. Start typing
  to jump to the latest match in the loaded messages. **Older** and **Newer**
  move between hits. **Search earlier** checks up to five more pages at a
  time. Search skips locked messages and checks only the displayed part of
  long messages. Your search terms stay in the pane.
- Click the room name for **Room info**. Under **Threads**, choose **Timeline**
  for time order or **Grouped** for a count and preview of loaded replies.
  In Grouped mode, use a message’s **… → Reply in thread** to start one.
  Ordinary quoted replies stay in the timeline.
- Click a preview or choose **… → Threads** to browse the current room’s
  threads. Threads, room info and member profiles open on the right when
  space permits. Use **‹** to go back. The room keeps its own draft.
- Choose **New room** to create an encrypted, invite-only group. Check the
  account, enter a name, then search for people or add full Matrix IDs for
  people and bots. Review the list before creating the room. Copy the room
  link from the confirmation or Room info.
- Reply, edit your own text, or hover over a reaction to see who reacted.
  Click your highlighted reaction to remove it. Servers can read standard
  emoji reactions even in encrypted rooms.
- Click a photo to view it across the window. Press **Ctrl+C** to copy it
  and **Esc** to return. You can also right-click a photo and choose **Copy image**.
  For the largest available copy, open the photo and wait for it to finish loading.
- Paste an image, attach a document with **+**, or play audio and video
  inline. Playback requires your system's `libmpv.so.2` and Linux with
  Landlock ABI 3 or later and seccomp. If the sandbox can't start, you can
  still download the recording. See [files and dictation](app/RECIPE.md#files-emoji-and-dictation)
  and [links and media](app/RECIPE.md#matrix-links-and-media).
- Confirm a call just below the phone or camera icon. Calls require a trusted
  LiveKit service and start with the microphone muted and camera off.
  Open the room for incoming video. On Linux x86-64, choose **Share camera**
  after someone joins. Camera support is experimental.
- In encrypted direct calls, a compatible bot can send live captions to the
  calling desktop. After hangup, **Show transcript** opens its saved account
  of the call. Use **Reply in thread** to keep follow-ups together. Anyone
  with access to that room history can read the saved transcript.
- In unencrypted rooms, **Enable sending** allows posts in that room until
  you turn it off or the reader exits. The server can read those messages.

## Agent Chat

Agent Chat is an optional view of a running Claude Code or Codex session.
You can use it without a Matrix account.

![A sample Codex session in Chat with three expanded tool calls](app/agent-preview.png)

Install the [host tools](#agent-hosts) on the agent machine and start Claude
Code or Codex in a Herdr terminal. For Codex, put **Thread ID** first in
the status line with `/statusline`. Claude Code needs a session record for
the foreground process.

Press **Ctrl+Shift+Space** to switch between Terminal and Chat in the same
tab. Switching views leaves Matrix sharing unchanged.

- Type below the conversation and press **Enter**. Choose **Compose** to keep
  a message box in Terminal. Switch back to Terminal for approval prompts.
- Expand grouped tool calls, copy a code block or scroll up for older messages.
  **Latest** returns to the newest page. **Stop** requests an interrupt.
- On a remote session, choose **… → Branch** on a prompt or reply to start
  another tab with the conversation through that message. Files keep their
  current contents.
- **Matrix** on an agent tab starts or checks sharing of **new** messages.
  Earlier messages stay local. The [mirror](app/RECIPE.md#sharing-an-agent-session)
  requires extra host tools. Signing in alone never starts a mirror. Click
  **Matrix** again to check its status. The mirror keeps running.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| **Ctrl+F** | Find Matrix rooms and invitations |
| **Ctrl+1** to **Ctrl+9** | Select a visible sidebar row across machines |
| **Ctrl+T** | Add a terminal tab to the current Space |
| **Ctrl+Shift+Space** | Switch between Terminal and Agent Chat in the same tab |
| **Ctrl+Shift+F** | Find text in the terminal |
| **Ctrl+Shift+P** | Open Herdr’s command palette |
| **Shift+Enter**, **Ctrl+Enter** or **Alt+Enter** | Insert a line break in the composer |

The [shortcut guide](app/RECIPE.md#chat-list) explains how to change bindings
in `keys.json` and pass keys through to the shell.

## Build the Linux bundle

Both packages target Linux x86-64 and the Herdr App 0.1.21 mod API. Use a desktop
session with a working Vulkan driver. The Agent Chat build needs Rust 1.99
or later and a C toolchain. The packaging scripts use Bash, jq, GNU
coreutils and binutils. Keep the compiler's standard library notices in
`share/doc/rust` under the Rust sysroot. Builds with Matrix also need the following.

- Install Clang++, libclang, CMake and pkg-config.
- Install development headers for D-Bus, GLib (including GObject and GIO),
  ALSA and PulseAudio, plus the Linux video4linux headers.
- For a distributable Matrix package, [build the Linux WebRTC SDK](docs/webrtc-linux.md)
  with the supplied recipe. The SDK LiveKit downloads for development has
  different codecs and will fail the package checks. Set
  `LK_CUSTOM_WEBRTC` to the complete SDK directory for both the build and
  packaging. We tested with Clang 21. Set `CXX` if your compiler has a
  versioned name such as `clang++-21`.
- For Matrix, the desktop needs an unlocked Secret Service keyring.
- The separate media worker loads the desktop's `libmpv.so.2` with ALSA
  support. We tested `libmpv2` 0.37 on Ubuntu 24.04. Chat and calls work
  without it. Run
  `bash app/checks/media.sh /path/to/bundle` with FFmpeg to check playback
  using synthetic clips and a virtual speaker.

### Choose the mods

Run one build command from the repository root, then package it before
building another variant. Cargo writes each variant to the same output path.

```sh
# Matrix and Agent Chat with their Rust helpers
bash app/scripts/build-linux.sh

# Matrix rooms, settings, files and calls
bash app/scripts/build-linux.sh matrix

# Agent Chat and its standalone reader
bash app/scripts/build-linux.sh agent-chat

# Optional NVIDIA camera encoding on Linux x86-64
bash app/scripts/build-linux.sh both-nvenc
# Or use matrix-nvenc for Matrix alone
```

The standard Linux x86-64 build uses software VP8 for outgoing video.
Optional NVIDIA builds need libclang at build time. They use
[nvcodec-rs](https://github.com/shiguredo/nvcodec-rs) to encode H.264 on a
supported NVIDIA GPU with a compatible driver. If the encoder is unavailable
or fails, Cerebro tries software VP8. No NVIDIA driver ships in the bundle.

Each call starts with the camera off. Once another participant joins, choose
**Share camera** in the call bar. Choose **Stop camera** to stop sending video.
**Mute** controls only the microphone.

The room shows one incoming video above the chat, giving screen shares
priority, and a small preview while you share your camera. These experimental
previews update up to 8 times a second. Switching tabs hides the previews.
To stop sending, use **Stop camera** or hang up.

To test the encoder and a local WebRTC receiver on an NVIDIA
machine without opening a camera, run

```sh
cargo test --locked -p twayblade-media --features nvenc --lib camera::nvenc -- \
  --include-ignored --skip no_device_selects_raw_video
CUDA_VISIBLE_DEVICES=-1 timeout 30s cargo test --locked -p twayblade-media --features nvenc \
  --lib no_device_selects_raw_video -- --ignored
```

The script remaps local Rust source paths and builds the matching tools.
Agent Chat packages include the observer and branch tools in `bin/`.
Install the pair on each [remote agent host](#agent-hosts). Branching
requires a remote agent. Only the combined build offers Matrix sharing.

Choose either packaging command below. Each creates a new directory outside
the checkout. To switch builds, quit Cerebro and run `./cerebro` in the
new directory. The installer updates the same profile. It removes unchanged
files for disabled mods and keeps accounts, room bindings and custom files.
Existing Matrix tabs explain how to restore the room when Matrix is off.
Use `./cerebro --install` to update the profile without opening a window.
This command stops if it finds edited mod files or cannot safely update
shortcuts or the layout. A normal launch warns and opens the existing
profile. Run the installer from a terminal to see the affected file.
The first launch creates the layout from Herdr's main layout.

### Test a development build

Run `./cerebro --dev` in the new bundle to use a persistent test desktop.
It has its own home, Core state, Matrix stores, keyring entries and worker
sockets. Test profiles use `$XDG_DATA_HOME/cerebro-development`, normally
`~/.local/share/cerebro-development`. Run `./cerebro --dev --install` for
an install without a window. Always include `--dev` for this profile.

Use test accounts. The development profile shares your operating system
permissions. Use a separate OS account for untrusted software.

### Use an installed Herdr App

This package uses the desktop’s `herdr-app` and `hc` commands. It leaves their
dependencies unchanged. The upstream 0.1.21 binary lists affected versions of
[rsa](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) and
[p521](https://rustsec.org/advisories/RUSTSEC-2026-0662.html). Use the full
package for the corrected runtime.

```sh
sh app/scripts/package-linux.sh "$HOME/herdr-cerebro-bundle"
```

### Include Herdr App and Core

Build Herdr App from the pinned upstream source with Cerebro’s LLRT adapter.
It keeps the standard mod API and uses rsa 0.10.0 and p521 0.14.1. The build needs
Herdr’s [Linux build prerequisites](https://github.com/herdrdev/herdr-app/tree/v0.1.21),
including Zig 0.16. Set `runtime` to the directory containing `bin/hc` and
`licenses/Herdr-Core-NOTICES`. The desktop’s existing installation stays intact.

```sh
git clone --depth 1 --branch v0.1.21 --recurse-submodules --shallow-submodules \
  https://github.com/herdrdev/herdr-app.git "$HOME/herdr-source"
herdr_dist="$HOME/herdr-runtime"
bash app/scripts/build-herdr.sh "$HOME/herdr-source" "$herdr_dist"
runtime="$HOME/cerebro-runtime"
sh app/scripts/package-linux.sh "$HOME/cerebro-bundle" "$herdr_dist" "$runtime"
```

To produce both standard archives together, run the default build and
use the same runtime directories. The new directory contains two Linux
archives, their `SHA256SUMS` and a `gallery/` directory. Both archives ship
identical mods and helpers. The Gallery directory is a Herdr layout generated
by the same build. Its README points to the matching add-on release.

```sh
bash app/scripts/build-linux.sh both
bash app/scripts/package-pair.sh "$HOME/cerebro-packages" "$herdr_dist" "$runtime"
```

### Share the Herdr layout

The repository root doubles as a Herdr Gallery layout. Edit the originals
under `app/mods/`, `app/shared/` and `app/gallery/`. After a change,
build the default helper and export to a new directory. Run these commands
from the repository root.

```sh
cargo build --locked -p cerebro --bin cerebro
out=$(mktemp -d)
"${CARGO_TARGET_DIR:-target}/debug/cerebro" --export-herdr "$out/gallery"
diff -ru mods "$out/gallery/mods"
```

Review the differences and update `mods/`, `layouts/`, `keys.json`,
`RECIPE.md` and `preview.png` together. Remove generated files the new
export no longer contains. The root README also covers source builds.
The exported README is the installation guide for a standalone layout.
Keep the download links on the latest published version.

Run `sh app/checks/gallery-install.sh "${CARGO_TARGET_DIR:-target}/debug/cerebro"`
to compare the Gallery files and test the installer in a temporary profile.
Copying the layout shows setup instructions until the user installs the
matching tools. Keep binaries and personal settings out of the repository.

### Agent hosts

Open Chat on a remote Claude Code or Codex tab. If Herdr can't find
`chat-observer`, Chat offers to install both `chat-observer` and
`chat-branch`. Check the machine name and choose **Install on** that
machine. Cerebro transfers only the two bundled tools over Herdr Core
and checks their hashes and versions. Choose **Check again** to retry
without installing.

Automatic setup requires a compatible Linux x86-64 host with GNU
coreutils and `~/.local/bin` on the remote Core's PATH. It keeps existing
files and refuses conflicting binaries or links, including a symlinked
`~/.local` or `~/.local/bin`. For a manual install, run these commands
on the agent host from the bundle directory.

```sh
mkdir -p "$HOME/.local/bin"
install -m700 bin/chat-observer bin/chat-branch "$HOME/.local/bin/"
```

To build the tools on the agent host from source, run these commands instead.

```sh
cargo build --locked --release -p agent-chat --bins
out="${CARGO_TARGET_DIR:-target}/release"
mkdir -p "$HOME/.local/bin"
install -m700 "$out/chat-observer" "$out/chat-branch" "$HOME/.local/bin/"
```

For a remote host, copy both binaries to the equivalent location there.
In a local Cerebro terminal, replace `my-host` with the machine name and
check that Herdr Core can find both commands.

```sh
hc exec --on my-host -- sh -c 'command -v chat-observer && command -v chat-branch'
```

If you only need Agent Chat, see the
[standalone kit instructions](app/RECIPE.md#package-agent-chat-alone).

## Test Agent Chat on macOS and Windows

These developer checks cover the standalone Agent Chat mods and helpers.
The public download still requires Linux x86-64.

From the source checkout, use Rust 1.99 or newer and Node.js 18 or newer.
Run these commands in a terminal or PowerShell. They use the default Cargo
output directory.

```sh
cargo build --locked -p agent-chat --features reader --bins
cargo build --locked --no-default-features --features agent-chat --bin cerebro-agent-reader
node app/checks/agent-port.mjs
```

The test reads synthetic Claude and Codex conversations. It needs no
Matrix account, agent login or running Herdr Core. To inspect the mods
with your installed Herdr App, stage a fresh profile outside this checkout.
Choose a directory that doesn't exist yet.

```sh
node app/scripts/stage-agent.mjs target/debug ../chat-test
herdr-app check ../chat-test/mods/cerebro-agent
herdr-app check ../chat-test/mods/cerebro-views
```

The staging script never edits your current profile. Use Terminal to
reply on Windows. Dictation, speech playback, image paste and automatic
setup of remote Linux tools still require a Linux desktop.

## Build the add-on on macOS or Windows

The tester build includes Matrix messaging and Agent Chat on Apple Silicon
and Windows x64. Use Xcode command line tools on macOS or the MSVC toolchain
with C++ build tools on Windows. Keep `DOCS_RS` unset.

Use the feature flags below. They omit calls and the LiveKit WebRTC SDK.
The default developer build includes calls and downloads that SDK. Keep
those builds for development. The Linux release has separate codec checks.

Run these commands from the source checkout. The last one installs into a
temporary Herdr profile, checks both tools, then uninstalls. It never signs in.

```sh
cargo build --release --locked -p agent-chat --features reader --bins
cargo build --release --locked -p cerebro --no-default-features --features matrix,agent-chat
node app/checks/addon-port.mjs target/release
```

To try it in Herdr, start Herdr once and close it. Stage the 3 programs in
a new folder. Keep the folder in place while the add-on is installed.

On macOS, the helper looks for `herdr-app` on PATH and in `~/.local/bin`,
then checks for Herdr.app in `~/Applications` and `/Applications`.

```sh
dest="$HOME/cerebro-test"
node app/scripts/stage-addon.mjs target/release "$dest"
"$dest/cerebro" --install-herdr --dry-run
```

On Windows, use PowerShell. The default Herdr profile is
`%USERPROFILE%\.config\herdr-app` unless you set `HERDR_APP_HOME` or
`XDG_CONFIG_HOME`. If `herdr-app.exe` is missing from PATH, the helper
also checks `%LOCALAPPDATA%\Programs\herdr-app`.
Keep both the package and Herdr profile private
to your account, SYSTEM and Administrators. The installer rejects shared
folders, including folders that give other users read-only access.

```powershell
$dest = Join-Path $env:LOCALAPPDATA cerebro-test
node app/scripts/stage-addon.mjs target/release $dest
& "$dest\cerebro.exe" --install-herdr --dry-run
```

Review the paths, then repeat the last command with `--backup` in place of
`--dry-run`. Restart Herdr and press Ctrl+Shift+L until Cerebro appears.
To remove it, close Herdr and run the same program with `--uninstall-herdr`.

Save audio and video attachments to Downloads for playback. Images open in
the viewer. Use + to attach a file. The add-on can send Agent Chat replies
only when Core can verify the foreground agent. Native Matrix sign-in,
credential storage and interactive Herdr use still need testing.

To reproduce the preview packaging, use the same Rust release on both hosts.
Run `bash app/scripts/preview.sh notices TARGET` on Linux with Rust docs
installed. Copy `inventory/TARGET` into the same checkout on the target host.
Run `bash app/scripts/preview.sh package TARGET` there using Bash (Git Bash
on Windows). Use `aarch64-apple-darwin` or `x86_64-pc-windows-msvc` for
`TARGET`. The script checks the commit, compiler, dependency inventory
and enabled features, tests the add-on and creates a tarball. The Windows
download repacks that folder as a ZIP.

## How it works

- The [desktop launcher](app/src) installs the selected mods and routes
  commands. Matrix and Agent Chat share [cerebro-core](crates/cerebro-core)
  for drafts, attachments, clipboard access, dictation and Herdr commands.
- [cerebro-matrix](crates/cerebro-matrix) handles accounts, encrypted sync,
  rooms, attachments and calls. For audio and video attachments it starts
  [cerebro-media](crates/cerebro-media) and waits for sandbox setup before
  sending the selected recording. The worker returns PCM audio and bounded
  video frames. The Agent Chat package omits the Matrix SDK, keyring,
  media worker and LiveKit when built alone.
- [Herdr mods](app/mods) use QuickJS to describe native widgets. Matrix and
  Agent Chat share the [conversation renderer](app/shared/conversation.js)
  and [composer](app/shared/composer.js).
- The [Rust observer](crates/agent-chat) reads session journals on the agent
  machine and emits ACP updates. The composer sends prompts through Herdr
  Core to the selected terminal.

The [native Rust preview](docs/native-preview.md) builds its own GPUI desktop.
Its source and build instructions remain available separately.

## License and notices

Cerebro contributions use AGPL-3.0-or-later. See [LICENSE](LICENSE).
The imported components retain their licenses and attribution.

The Cornball logo may travel only with unmodified official Cerebro builds.
Source builds and forks use a generic Matrix badge by default. If you
start from an official bundle, omit `server_cornball.png` when repackaging.
cornball.ai reserves all trademark rights.
See the [logo terms](LICENSES/LicenseRef-Cornball-Logo.txt) and
[Matrix icon attribution](app/assets/NOTICE).

- [Herdr App](https://github.com/herdrdev/herdr-app/tree/3b155aa71d8945d8fc3c5fbeb2be9ac711ce7885)
  supplies the desktop shell, terminal and patched GPUI sources. See
  [desktop/LICENSE](desktop/LICENSE) and [desktop/THIRD-PARTY-NOTICES](desktop/THIRD-PARTY-NOTICES).
- [Twayblade](https://github.com/zerw0/twayblade/tree/925d5cbec05f889255517bde89803f5943ba3af2)
  supplies the chat components and Matrix integration. See [matrix/LICENSE](matrix/LICENSE).
- [Ghostty](https://github.com/ghostty-org/ghostty/tree/291fd050b9e9c293c8adb6a140742649b7e42d3a)
  supplies libghostty-vt. See [vendor/ghostty/LICENSE](vendor/ghostty/LICENSE).
- [LLRT](vendor/llrt_crypto/README.md) supplies the JavaScript crypto adapter.
  See its [license](vendor/llrt_crypto/LICENSE) and [notice](vendor/llrt_crypto/NOTICE).

The native preview integrates these components. The Linux packager writes
`rust-packages.tsv` and `rust-notices` for the selected Cargo runtime crates.
`COPYRIGHT-library.html` and `licenses/` cover the Rust standard library.
Matrix builds also include `WebRTC-NOTICES` and `WebRTC-SHA256SUMS`.
The desktop distribution supplies libmpv and its codecs. Before distributing a
build, review the notices and arrange access to the matching source code.
