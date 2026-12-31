# Native Rust preview

This preview builds a GPUI desktop from the Rust sources in this workspace.
For the default client, follow the [stock Herdr instructions](../README.md).
Run the commands below from the repository root.

## Matrix sign-in

The preview and the [Herdr client](../BUILD.md#matrix) share a Matrix device
on the same desktop account. Only one client can hold the device lock.

For a password-only server, quit Cerebro and allow 30 seconds for the reader
to exit. Start the preview with `open-chat`, sign in, then quit the preview
without signing out. Reopen Cerebro and select the account in Matrix settings.
Keep the desktop keyring unlocked while switching clients.

## Agent Chat

Chat and Terminal are two views of the same running agent. Switch views in the
selected pane. For Codex, put Thread ID first in the status line. Claude Code
needs a session record for the foreground process. Answer approvals in Terminal.

Matrix is optional for this path. Signing in adds human conversations and room
messages to the same window. A room can link to an agent, but room membership
doesn't grant access to its terminal.

## Source guide

| Component | Responsibility |
| --- | --- |
| `desktop` | GPUI window, Spaces, tabs, panes and the connection to Herdr Core |
| `desktop/src/window/attached.rs` | Identify sessions and send through the terminal |
| `crates/agent-chat` | Convert Codex and Claude records into a timeline of ACP updates |
| `matrix/crates/app` | Chat UI, composer, tool cards and Matrix client |
| `crates/launcher` | Launch the integrated preview with its own local workspace |
| `qa` | Isolated Codex and GPUI regression fixtures |

The observer is read-only. It watches the journal on the machine running the agent.
Each line of output is an ACP `session/update` notification. It has no prompt RPC,
Matrix login or agent startup path. For remote panes, make `chat-observer`
available on the SSH host. The desktop checks that the selected pane and its
terminal still match before sending input. No second agent session starts.

In the preview, the observer reads the last 12 MiB of a journal and skips
individual records larger than 2 MiB. The preview retains at most 600 rows. Command and file details
are limited to 4,096 characters per field. They can contain sensitive input.
The observer omits reasoning, raw results and environment objects.

## Build on Linux x86-64

This workspace has one Cargo lockfile. The desktop build uses Rust 1.99 or later,
Zig 0.16, Clang and libclang, pkg-config, and the native development libraries
for GPUI, WebRTC, PipeWire, ALSA, XKB, Wayland and X11. Use a populated Cargo,
Zig and WebRTC cache for offline builds. The lightweight observer alone needs
only the Rust toolchain and its crate dependencies.

```sh
cargo test --locked -p agent-chat
cargo build --locked -p agent-chat --bin chat-observer
```

For the desktop, use the system toolchain or set `CEREBRO_TOOLCHAIN` to an
unpacked Linux compiler and library bundle. See
[scripts/linux-cargo.sh](../scripts/linux-cargo.sh) for the expected paths.
To keep dependencies offline, set `CARGO_NET_OFFLINE=true`.
The wrapper respects `CARGO_BUILD_JOBS` and `CARGO_TARGET_DIR`.

```sh
export CARGO_PROFILE_DEV_DEBUG=0
bash scripts/linux-cargo.sh build --locked -p herdr-app -p agent-chat -p cerebro-launcher
bash scripts/linux-cargo.sh test --locked -p twayblade --lib
```

To stage a stripped debug package, set `RUNTIME` to a trusted directory with
`bin/hc`, `licenses/Herdr-Core-NOTICES` and `licenses/libwebrtc-LICENSE.md`.
You can also include `bin/cerebelo`.
The output directory must be new. The script leaves account data and the agent
catalog out of the bundle.

```sh
RUNTIME="$HOME/cerebro-runtime"
bash scripts/linux-package.sh "$RUNTIME" ./dist-preview
bash scripts/test-attached.sh ./dist-preview
./dist-preview/open-chat
```

The graphical test uses Node.js, Codex, Xvfb, D-Bus, xwininfo and XTest.
Install the X11 and XTest development headers to build its input helper.
It starts real Codex processes with a loopback model fixture, a disposable home,
a private Core session and no Matrix credentials. It tests one tab and the third
of four tabs sharing a directory. It checks both turns in the chosen journal
and the absence of that follow-up in every other journal. It also tests room
panes, including R and nested terminals when the system provides R and `script`.
