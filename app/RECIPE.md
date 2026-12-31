# Matrix Spaces and Agent Chat

[Cerebro](../README.md) uses one Herdr conversation view for Matrix rooms
and attached Claude Code and Codex threads. The Rust helpers read each source
independently.

## Try it

For a layout in your **existing Herdr profile**, use
[the Gallery installer](../README.md#before-you-start).
The steps below describe a separate Cerebro window.

1. Choose `herdr-cerebro` to use an installed Herdr App and Core, or
   `cerebro` to use the included versions. On your trusted desktop, run
   `./cerebro` from the extracted folder. It installs Matrix and Agent Chat
   in Cerebro’s own Herdr profile. Finish calls, uploads and sign-ins before upgrading.
   Close the old window. For builds before dev30, wait 30 seconds for the
   reader to exit. Newer readers check the build before taking requests.
   If you use the native preview, quit it without signing
   out first. Only one client can use a Matrix device at a time.
   If **Choose a Herdr Core** appears, select an existing trusted Core to
   share its running terminals, or choose **Start separately**. Cancel
   leaves the choice open for next time.
2. For Matrix, open the sidebar gear and select **Matrix**, or press
   **Ctrl+Shift+P** and find **Matrix settings**. In **Accounts**, enter
   a server name or HTTPS address and choose **Continue**. Verify the
   server, then choose **Sign in with browser** or **Single sign-on**.
   For a [password-only server](../docs/native-preview.md#matrix-sign-in),
   sign in through the native preview. Use **Add account** for another
   account. All accounts sync together. If both accounts joined a room,
   select the row with the sender you want. **Make default** selects the
   account for new rooms and sharing. Each Space keeps its original sender.
3. Press **Ctrl+F** to search joined Matrix rooms and invitations by name or ID.
   From a Matrix pane choose **… → Find in room** to search message text locally.
   Use **Search earlier** to check older pages. Choose **Room info →
   Threads → Grouped** for thread previews. Click a preview to read the
   topic and its replies together. Choose **… → Reply in thread** to start
   a thread in Grouped mode. Text and attachments follow the open thread.
   Use **… → Threads** for a list and **‹** to go back to your room draft.
   Counts reflect the loaded history.
   **Find in room** searches the full loaded timeline, including replies.
   You can also paste a Matrix room link, search by person or alias, or type
   a GroupMe number such as `group:123` when the bridge supplies it.
   Newly joined rooms appear in the sidebar for 48 hours or until opened.
   A join alone adds no unread messages.
   **Search or run** and **Ctrl+Shift+P** also offer **Search Matrix rooms**.
   **New room** creates an encrypted, invite-only room. The homeserver can
   read the name. Members see history from when they join. Add each invitee
   from search results or enter a full Matrix ID, then choose **Create and
   invite**. For an empty room, choose **Create room**. Copy the link on
   the confirmation screen. If sync takes a moment, retry **Open room**.
   To link a thread, use **Copy link** on its first message or **Copy thread
   link** on a reply. A link grants no access to the room.

   Use the arrow keys and Enter, or click a result. Esc cancels. Each selection
   opens or reuses a Space with a Chat tab. **Ctrl+T** adds a terminal.
   Herdr requires a process to create a Space. The launcher starts a background
   sleep and closes its tab as soon as Chat opens. On upgrade the launcher
   puts away the old default Terminal tab in a matching two-tab room. Herdr
   keeps it running. You can restore it from the settled tabs list.
   **Ctrl+1** through **Ctrl+9** and **Alt+1** through **Alt+9**
   select the corresponding visible rows in the Cerebro layout.
4. To send a new message in an encrypted group, DM or Note to Self, type
   text and press **Enter** or **Send**. Check the room in the header first.
   In encrypted rooms the composer checks the encrypted event permission.
   Reactions have a separate permission. In an unencrypted
   room, **Enable sending** asks for confirmation for that room until you
   choose **Stop sending** or the reader exits. Servers can read these posts.
   Hover over a human message to reply or react.
   On your own plain text messages, choose **More → Edit** and then **Save**.
   Cancel with **×**. Editing keeps your regular draft and reply separate.
   In an encrypted bot DM, type a prompt in the same box. Use **More → Reply**
   on a bot message to link your response to it.
   The smile button opens a row of emoji beside the message.
   Hover over a reaction to see up to 16 names and a count of any others.
   Your own reaction appears first as **You**. Click a highlighted reaction
   to remove yours. Matrix servers can read
   standard emoji reactions even when the message text is encrypted.
5. In a Claude or Codex terminal press **Ctrl+Shift+Space** to read that
   conversation. Press it again to return. Chat and Terminal switch the main
   area of the same tab. In a split tab, Chat fills the work area for the
   focused agent. Terminal restores the split tree. Use Ctrl+Shift+P → Agent
   Chat from a focused agent or Choose agent thread for the separate picker.
   Send prompts from the box below Chat. In Terminal, use **Compose** to keep
   the box visible. Each view keeps drafts by thread. Enter submits through Herdr
   Core. In either composer or Matrix, use **Ctrl+Enter**, **Alt+Enter** or
   **Shift+Enter** for a new line. Check Terminal if delivery is uncertain. A sent prompt appears in
   Chat once the agent records it. Keep Thread ID first in the Codex status
   line. A custom shortcut wins.
   The launcher switches from stock main to the Cerebro layout on first
   install. For a custom layout, select Cerebro with Ctrl+Shift+L.
   If upgrading from a build with Replide, save any scripts and close their
   panes before upgrading. Development of that editor is on hold.
6. Hover on an agent answer to copy it. On your prompts or human messages,
   choose **More → Copy**. Matrix messages with event IDs also offer
   **Copy link**, **Copy room ID**, **Copy event ID** and **Copy user ID**.
   Each fenced code block has its own **Copy code** button in either view.
   Long messages label the message copy action as an excerpt.

## Sharing an agent session

To share new messages from the current session, click **Matrix** on the
agent tab. The transcript, draft and view stay in place. Earlier history
stays local. The host controls which approved devices may direct the agent.

Sharing requires two tools on the machine running the agent. Install
`cerebelo-mirror-session` in `~/.local/bin` and a Cerebelo build supporting
`sessions chat-binding` in `~/.local/bin/cerebelo`. If another program needs
an older Cerebelo, install the compatible build at
`~/.local/libexec/cerebro/cerebelo` instead. Cerebro checks that path first.
Regular Matrix rooms and local Agent Chat work without these tools.
When a remote host lacks `chat-observer`, Chat offers to install it with
`chat-branch` in `~/.local/bin`. Check the machine name before clicking.
The host must run compatible Linux x86-64 binaries and have that directory
on the Core's PATH. Setup leaves existing files alone. For upgrades,
replace both tools together. Matrix sharing still needs its own tools.

Open **Matrix invitations** and accept the invitation. Click **Matrix**
again to check the account, session, encrypted room, peer and marker.
This button cannot stop an active mirror.

## Chat list

**Ctrl+F** opens Matrix room search. Its global `ctrl-f` entry in the Cerebro
profile’s `keys.json` can be changed or removed to restore the terminal
shortcut. The launcher migrates the previous global palette default once.
Custom commands and deleted bindings survive upgrades.
**Ctrl+Shift+P** opens the command palette. **Ctrl+Shift+F**
keeps terminal search.

**Ctrl+N**, **Ctrl+Shift+N** and the sidebar **+** create a Space in the selected machine's
home. The mod uses Herdr's local home and asks a remote Core for HOME using
`printenv HOME`. A failed lookup leaves the current Space alone. **Ctrl+T**
and the tab-bar **+** open a tab. **Ctrl+W** closes the current tab.

These browser shortcuts take over next history entry, transpose characters and
delete previous word in shells with Readline defaults. **Ctrl+Backspace** still
deletes a word. Edit the profile's `keys.json` to override them. For a key
bound under both `global` and `layout:cerebro`, remove both entries to pass
it through to the terminal. Restarting preserves your changes.

Choose **Settings → Look → Chat list** or click **By conversation** or
**By Space** above the list. The two controls use the same preference.

- **Conversations** uses the agent tab's title with the Space underneath.
  An unnamed tab uses the live thread title when available. Codex thread IDs
  stay in the terminal. Matrix rooms keep their room names.
  A Space with only terminals keeps one row. Its newest terminal sets
  its initial time. If you use the optional Script pane, a successful
  Save, Save As or Run updates that tab's time and counts as Active for
  5 minutes. Switching tabs leaves the order alone.
- **Spaces** combines tabs in one row. An unread reply takes precedence
  over a working tab. Select the row to see the newest unread conversation.
  The badge adds up unread messages and finished agents.

The sections show pinned rows, unread conversations, active work and
the remaining rows. An unread pin moves to Unread until you read it.
Unread includes human messages and finished replies. The reader skips typed
progress notices and tool updates. Select a new room here to open its Space.
Unread works even with all Matrix tabs closed in the Cerebro layout. The
**Matrix invitations** row lists the sender and room IDs. **Accept** joins
the room and opens its Space. **Decline** dismisses the invitation.
Click a heading to fold it. Ctrl+1 through Ctrl+9 and the
Alt equivalents count visible rows. The layers button sorts all rows by
activity. Click the clock to restore the sections.

Hover over a row to pin it. Agent pins use Herdr's terminal pin in both
lists. Room and Space pins stay in this Herdr profile. A pinned member
brings its Space to the top. Use the layers button on that row to see
which conversations are pinned. Unpin them individually.

Room messages, Herdr agent status reports, prompts from Compose and the
attached thread's last observed message set the order within each section.
Events can take a few seconds to appear. Focusing a row leaves the order
alone. Rows without timestamps keep their relative order at the bottom.
Remote rows show the machine name.

Click the chevron beside Agents or the title to fold it or restore the
previous split. The stock sort menu and agent
rows come from Herdr 0.1.21. The bundled agents.js matches sheet-side/agents.js
byte for byte. Herdr restricts JavaScript imports to each mod's directory.

## One shared conversation view

Edit `shared/conversation.js` once. The launcher embeds those bytes once and
installs them beside each enabled entry point for Herdr's local module imports.
Both views share sender groups, bubbles, time labels, scrolling and actions.
Herdr's TextView renders Markdown from message text with raw HTML disabled.
Single line breaks in chat remain visible, including between formatted lines.
The renderer adds Markdown hard breaks only to its display copy.
Images in Markdown stay as text. Only HTTP and HTTPS links open on click.
The Copy action keeps the source text. The local Noto glyphs cover the
reaction picker, reaction counts and ordinary messages. Native text handles
complex Markdown spans, code and glyphs outside the bundled set.
The switch bar takes the place of the conversation header in attached Chat.
Both adapters use the same input controls. Reading above the end preserves
your scroll position.

The agent composer uses `hc connect` for the active Core session. It checks
the terminal address, creation time, process IDs, foreground program, status
and thread before calling `terminal.send` on the same connection. A blocked
prompt stops the send. If the connection drops before Core confirms delivery,
check Terminal before retrying. Cerebro never resends the prompt automatically.

As in Cerebro2, messages join when the speaker is unchanged, time advances
by less than 5 minutes, and both messages fall on the same local day.
The buttons follow the Flutter per-message rule. Human messages get React
and Reply when supported. Agent replies get Copy. Matrix bots also
offer Reply under More in eligible encrypted conversations.
Reply previews and reaction counts reflect the loaded messages. A reply to
a message outside that window shows “Earlier message”. The picker offers
8 emoji.
The reader recognizes native assistants, explicit assistant turns from the
room's transcript relay, marked remote sessions and self-declared bot commands.
It does not import Flutter's personal bot catalog. These are display hints.

## Files, emoji and dictation

Choose **+** to attach one file up to 64 MiB. Add a caption or remove the
file with **×**. Nothing uploads until you press Send. In an encrypted
Matrix conversation, the SDK encrypts the file and posts it with the
caption. Remote agents receive a copy on their own host through `hc put`
and a path in the prompt. That copy stays on the agent machine.

Paste a screenshot with Ctrl+V in the message box on X11 or XWayland.
The bundled Rust reader accepts PNG and JPEG in the private runtime directory.
It stages a PNG when it fits. Large opaque photos may use JPEG to stay within
the 12 MiB limit. The same limit applies to the clipboard input. Use **+**
to attach an original file without conversion. Paste reads only in response to a non-text paste.
Remove the current attachment before pasting another. Sending or removing
the image clears the staged copy and its private thumbnail. The next paste
or Matrix worker startup cleans up abandoned copies older than a day.

Search the smile button’s picker by emoji name or shortcode. Enter inserts
the first result. In Matrix and Agent Chat, type `:he` for suggestions.
Use the arrows and Tab or Enter to pick one, or Escape to keep the text.
Finish a known shortcode such as `:heart:` to replace it immediately.
These actions edit the draft. Reactions keep their separate quick choices.

Click the microphone to record, then the square to transcribe. Finish
within 58 seconds. **×** discards a recording. The transcript stays in
the draft until you send it. Once transcription starts, cancelling can
discard the result but cannot recall audio already sent.

The Linux desktop needs `arecord`. Put one trusted Herdr SSH machine alias
in `speech-host` beside the desktop launcher. The reader checks this file
for each recording. Install the script below on that SSH host, with the
private speech service configured in `~/.config/cerebro/speech.dcf` and
credentials configured for gpu.ctl. The script uses stt.api with
`source = "gpuhost"` and has no cloud fallback.

```sh
install -m700 app/scripts/cerebro-transcribe.R ~/.local/bin/cerebro-transcribe
```

## Room info

Click the room name or choose **… → Room info** to copy a room link or ID. Room power
levels determine who can change the name, topic or avatar. Review the changes
before saving. Homeservers can read these fields even in encrypted rooms. Avatar
uploads use a cropped 512 px PNG. The bridge can replace shared room state.

Names come from the current room's member profiles. Hover on a name to see the
Matrix ID. If a room saved as a DM has more members, check its ID and select
**Open as group**. This clears the previous draft and any permission to send
unencrypted messages. The reader rejects account changes and encryption downgrades.

The gear uses a copy of the stock Herdr App 0.1.21 settings view with a Matrix
page. The stock Settings command still opens Herdr's original view. The gear's
copy has no access to Herdr's private list of unavailable layout options.

## Matrix links and media

Group chats show a sender's room photo beside the first message in a group.
Initials appear while the photo loads or if the bridge supplies no photo.
When the homeserver lacks a sender thumbnail, Cerebro tries the original
on the same server and crops it locally. Sender photos have a 512 KiB
limit and a 10 second deadline. They require HTTPS and refuse redirects.
The room header keeps the WhatsApp, GroupMe or Matrix badge.

In **Matrix settings → Link previews**, choose how the default account
loads site details. The default uses embedded titles, descriptions and
Matrix images, plus homeserver previews for simple HTTPS links in public
unencrypted rooms. **On request** keeps embedded cards and waits for
**Load site details** before sending a link to the homeserver. **Off** hides
cards. **Include private rooms** requires confirmation because it sends
eligible URLs from encrypted messages to the homeserver. Some homeservers
disable previews. The card opens the link in the message. Its first label
shows the actual destination host. Preview images load as you scroll to them.
Encrypted preview images load on click. Links with query strings, fragments,
encoded path segments or known invitation paths wait for a click.

PDFs and other Matrix documents show a file card, with a caption when present.
**Download** saves a private copy up to 64 MiB in Downloads. Existing files
stay intact. **Open PDF** opens a downloaded PDF in your desktop viewer.
For other files, **Show in folder** opens the download directory.

Small avatars next to a message time show who has read up to that point.
Hover for names. Cerebro uses the public read receipts other clients send.
Your own read markers stay private. Rooms and bridges that supply no public
receipts show no reader avatars.

Click a Matrix photo to open it across the Herdr window. Press **Esc** to
return to the same point in the conversation. Right-click a photo or use
its **…** menu for **Copy image**. In the viewer, use **Ctrl+C** or the
**Copy image** button. Copy uses the best available PNG at that moment.
If the notice says **Preview copied**, open the viewer and wait for the
larger image to load before copying again. The viewer loads up to 4096 px
per side and limits the PNG to 12 MiB. Keep Cerebro open until you paste.
On X11 or XWayland the reader owns the selection until another app copies
something or the reader exits, unless a clipboard manager saves it.
Press the round play button to listen to a recording. Once the player
knows the duration, click the waveform to jump to a position. Use **−10**
and **+10** to skip ten seconds even when the duration is unknown. The track
shows a dotted line when the sender omitted the waveform. Click the download
icon for a private copy in Downloads.

GIFs and videos marked as animations by the Signal bridge show a still
with a play button. Click to play once without sound. Click the last frame
to replay. The reader uses a Matrix thumbnail when available. Otherwise
it fetches the attachment for the preview. Each play downloads a fresh
copy. Animations above 12 MiB wait for a click.

Click a regular video to expand it. The Linux playback worker loads
`libmpv.so.2` from the system (`libmpv2` on Ubuntu). Supported audio and
video formats depend on the codecs in that installation. Playback also
needs seccomp and Landlock ABI 3 or later. Matrix image messages
can still show a static picture without the player.

Switching conversations stops playback. Images and preview pictures support
up to 12 MiB. Other attachments support up to 64 MiB. The reader checks the
declared download size and counts incoming bytes for both plain and encrypted
media. It stops oversized transfers and waits for the Matrix SDK to verify
encrypted attachments before displaying or saving them. The reader caches
private display images until the event leaves its history or the worker
exits. It also clears any leftover images at startup.

The reader starts a fresh worker for each recording. It sends the selected
bytes over a private socket after confinement. The worker uses a sealed
memory file and a virtual ALSA output. It has no network sockets, desktop
audio access or Matrix credentials. Rodio plays the returned samples on
the desktop. The reader makes temporary JPEG previews from raw pixels
and deletes them when playback stops. Calls use the separate LiveKit path.

## Verify a new Matrix session

Choose **Settings → Matrix → Accounts → Devices** beside the account,
or **Check keys** in a room with locked messages. On a new desktop choose
**Verify with another device**. You can also start on the other device.
Keep both apps open. When you see **Verify device** at the top of Cerebro,
check the account and device ID. Decline any request you did not initiate.

Choose **Compare emoji**. Confirm on both devices only if all 7 emoji
match in order. If any differ, choose **They differ**. If another device
already answered or the request expired, start a fresh request.

Keep any device that can read the conversation signed in. Cerebro refreshes
messages as room keys arrive. Verification alone cannot restore a key that
no device or backup has.

Matrix can limit requests to sessions that the account has already signed.
If this session is unverified and no request arrives, use an already
verified session or the new device’s recovery option.

## Tool calls

Successive calls share one collapsed row. The count shows failures and running
calls. Click the count to see the calls, then open a command to inspect the
details the observer supplied. A single call appears directly. The first call
identifies the group as more calls arrive. Status updates amend the original
call. The observer omits raw results, reasoning and environment values.

For Matrix the reader recognizes typed agent tool notices. Replies, reactions,
other kinds of messages, sender changes, run boundaries, dates and gaps of
5 minutes separate groups. Plain chat stays visible even if it mentions tools.

## Agent controls

**Stop** asks Herdr Core to interrupt the current turn once. Check the
reported result. If the provider needs input, **Review in Terminal**
shows its original prompt. Choose there and return with Ctrl+Shift+Space.

Choose **… → Branch** on a prompt or reply in a remote session. The
new tab includes that message and omits later messages. The original
session and files stay in place. This does not undo edits made after
the selected message.

Use the matching `chat-observer` and `chat-branch` on the agent host.
The helper copies the transcript through the selected record into a
private temporary file. Codex forks that file through its local app server.
On Linux the helper creates a separate Claude session file for that prefix,
assigns it a new session ID and opens it with `claude --resume`. This lets
Chat show the fork before its first turn. If Chat has no exact position,
it hides Branch.

Hover over an agent answer and click **Play** to read the displayed text
aloud. **Stop reading aloud** cancels that playback. This requires
`~/.local/bin/cerebro-speak` on the agent machine and `aplay` on the desktop.
The bundle omits `cerebro-speak`. This optional program must read text from
standard input and write a base64-encoded WAV file to standard output
(24 kHz, mono, 16-bit PCM). Cerebro skips fenced code and splits long
passages. For clipped answers, it reads only the visible excerpt.

## Current limits

The Matrix panel starts with up to 80 events. Scroll to the top for older
messages. After five pages the panel moves a window of up to 400 events
through the conversation. Scroll down for newer messages or click **Latest**
to return to the end. Click **↻** to refresh. If the reader restarts and
loses a deep history position, the panel returns to the latest messages.

The latest valid edit in the loaded window replaces the displayed body.
Replies and reactions reflect that window. The original event keeps its timestamp.
Redacted messages and plaintext messages in encrypted rooms stay hidden.
Missing keys show a placeholder.
The picker lists unread rooms first. Once you view the latest messages in a
focused room, Cerebro sends a private Matrix read receipt and a fully-read
marker for the last message shown. Other room members can't see this receipt.
If the last message is waiting for a room key, viewing its placeholder
clears the local badge without sending a receipt.
Reading on another device clears the matching unread count and in-app alert
when Matrix syncs. Swiping away an alert alone may leave the message unread.

Counts start after the first sync. Each account keeps room IDs, counts,
timestamps and up to 400 recent event positions per unread room in its
private reader directory. Cerebro keeps newer messages unread when a receipt
covers only part of the room. If it can't match a read position, open the
room at the latest messages to clear the count. Alerts omit names and text.

Cerebro saves each room's last message date separately from its unread count.
After an upgrade, a room with a Space may appear at the bottom briefly while
the reader checks its local timeline and, if needed, up to four pages of
recent Matrix history. This check leaves the room closed and sends no read
receipt. The date stays blank if the reader can't find a message.

The Rust helper syncs the existing Matrix stores while the view is running.
It needs an unlocked desktop keyring and a valid HTTPS session. Before using
the [native preview](../docs/native-preview.md#matrix-sign-in), quit Cerebro
and allow about 30 seconds for the helper to release the device lock.

Agent Chat uses the existing Rust chat-observer binary on the agent's machine.
Chat starts with up to 120 recent rows. Scroll to the top for earlier pages.
Scroll back down or click **Latest** to return. New activity leaves the
current page in place while you read. Older observers can show only the
latest page. Use the matching `chat-observer` for scrollback.

The reader checks the terminal
identity and session before displaying updates. Reading an agent requires an
attached terminal with an identifiable session and the observer installed on
that machine. Remote views use the existing Herdr Core connection.

While Codex displays pending messages, Chat shows their previews above
the composer. Codex decides when to deliver them. The preview reads the
attached terminal's last 32 rows, requires a matching session footer and
clears when the queue disappears. A narrow terminal or a different CLI
layout can hide the preview. These rows stay out of history and Matrix.

## Local data

The Rust helper requests Matrix thumbnails for linked rooms. It decodes
images under size limits and stores 80 px square PNGs in private-room/avatars.
Both the sidebar and chat header use shared/avatar.js. An upper-left badge
shows the bridge, bot or agent program where known. Matrix is the default
for a room without source metadata. Missing pictures use initials or emoji.
The badge identifies the source and confers no permissions.
For ordinary Matrix rooms the account's own server determines the badge.
The Matrix.org Foundation supplies the [official Matrix icon](https://matrix.org/branding/).
Bridge and bot badges take priority. Only official packages carry the
Cornball logo. The default package, public sources and executable omit
the artwork. Installing a package without the logo removes the stock
profile copy and uses the generic Matrix badge for cornball.ai.
See [server icon credits](assets/NOTICE),
[Cornball logo terms](../LICENSES/LicenseRef-Cornball-Logo.txt) and
[emoji credits](assets/EMOJI-NOTICE).


The installed profile is normally under `~/.config/cerebro/herdr`. The reader keeps
room and account bindings under private-room. The display name of an opened
Space is visible to Core. The Matrix panel uses local execution without a remote
machine argument. The composer passes its text to the helper through a
single-use file in the private desktop runtime directory. The helper unlinks
it before sending. A failed send keeps the draft in the input. A retry with
the same draft uses the same Matrix transaction ID.

Drafts, Matrix sockets and audio controls normally use `$XDG_RUNTIME_DIR/cerebro`.
If that directory belongs to the desktop user and its mode differs from `0700`,
Cerebro leaves it alone and uses `cerebro-private` beside it. Both the runtime
root and the directory in use must belong to the desktop user and have mode
`0700`. Cerebro refuses symbolic links at either location.

Keep the profile out of synced folders. Only install trusted mods and binaries.
They run with the desktop user's permissions. Keep agents off that account.

## Build

### First launch and upgrades

For unattended setup, use `./cerebro --install --core default` to select
the existing session named `default`, or `./cerebro --install --separate`
to reserve a new session name. Omit `--install` to open the app immediately.
The flags apply only to new profiles. Plain `--install` leaves the decision
to the first interactive launch. The picker reads local Core identifiers
and runs in a disposable Herdr profile. It checks the selected Core again
before saving the choice. Closing the picker cancels setup.

The upgrade check builds an earlier commit and the working tree. Pass the
commit of the previous release. CI uses the PR base. The check reopens
encrypted Matrix history using a disposable SQLite store and loopback
server, then checks the desktop settings, Core selection and room state.

```sh
sh app/checks/upgrade.sh "$previous_commit"
```

To test live terminal continuity on Linux, pass two full bundle directories.
The test uses Xvfb to open a local Space and another on a simulated remote
machine. It upgrades, checks the terminal IDs and focus, then opens a
development desktop alongside the upgraded one. It verifies separate
Spaces, Matrix worker sockets and keyring namespaces without signing in.

```sh
sh app/checks/desktop-upgrade.sh "$previous_bundle" "$candidate_bundle"
```

### Build and test the packages

See the [Linux bundle instructions](../BUILD.md#build-the-linux-bundle) for
prerequisites, Cargo feature flags and packaging. The installer records the
checksums of installed files in `private-room/installed.json`. It checks them before replacing
or removing a mod. If you edited an installed file, save your changes and
restore the original before switching builds. Removing the desktop controls
leaves existing mirrors on the agent host running.

The Matrix examples use disposable accounts on a local test server.
To regenerate the included color glyphs, run
`cargo run --locked -p cerebro-matrix --example emoji`
on the build machine with Pango, Noto Color Emoji and Unicode 15.1 data.
Compare the four PNGs and glyphs.js in target/emoji with assets/ before
replacing them. The emoji search index uses the existing native picker's
dataset. From the repository root, regenerate it with
`cargo run --locked -p twayblade --example emoji_index > app/assets/names.js`.
Desktop users need none of the generator tools.

Run these checks from the repository root. The JavaScript tests use Node.js
with `--experimental-default-type`. The profile tests use `jq`, build each
variant and switch between them in a temporary home directory.

```sh
sh app/checks/chat.sh
sh app/checks/launcher.sh
sh app/checks/features.sh
sh app/checks/replide.sh
cargo fmt --check -p cerebro -p cerebro-core -p cerebro-matrix -p agent-chat
cargo test --locked -p cerebro -p cerebro-core -p cerebro-matrix -p agent-chat
cargo clippy --locked -p cerebro -p cerebro-core -p cerebro-matrix -p agent-chat \
  --all-targets --no-deps -- -D warnings
```

With stock Herdr App on PATH, run `sh app/checks/quickjs.sh` from the root.
This renders 20 rows including long messages under the QuickJS deadline.
Set `HERDR_APP` to use a specific executable.
Run the same check on each installed mod. Compare both installed copies of
`conversation.js` with the shared source. Confirm the two shortcut presses
return to the starting pane and preserve unrelated key bindings.

### Package Agent Chat alone

The [standalone kit](standalone/RECIPE.md) uses stock Herdr without a Matrix
worker. Run these commands from `app/`. Choose a new
output directory outside the checkout. If you set `CARGO_TARGET_DIR`, use an
absolute path.

```sh
bash scripts/build-linux.sh agent-chat
out="$HOME/cerebro-agent-kit"
mkdir -m700 "$out"
release="${CARGO_TARGET_DIR:-../target}/release"
reader="$release/cerebro-agent-reader"
observer="$release/chat-observer"
sh scripts/package-agent.sh "$reader" "$observer" "$out"
```

The [packaging script](scripts/package-agent.sh) puts the mods, layout,
shortcuts, guide and preview in a private archive. It includes the shared
composer, `pending.js` and `history.js`, and takes `chat-branch` from the
same directory as `chat-observer`. Install both tools on the agent host.

## Prepare a source archive

Run these checks from the checkout root on Linux. The exporter packages
the committed tree at `HEAD`. It excludes the root agent instructions,
the vendored crash dump, working changes and Git history. It checks the
unpacked file list against Git and refuses to replace an existing archive.

```sh
bash app/checks/release.sh
bash app/scripts/export-source.sh ../cerebro-source.tar.gz
```

Run `bash app/scripts/release-screen.sh DIRECTORY` on each unpacked desktop
bundle too. The screen rejects the Cornball logo, including a renamed copy.
For an official package with the original logo, pass `--official` before
the directory. The screen verifies its checksum and the accompanying terms.
Set `CEREBRO_RELEASE_PATTERNS` to an external file of private
extended regular expressions, one per line, for both commands. Keep it
outside the checkout. The screen flags common credential formats and
unexpected files. Review matches against their packaged sources.
Run `bash app/checks/media.sh DIRECTORY` to check for unexpected shared
libraries and test playback with the system player and synthetic clips.
Record the commit and archive checksum privately. Inspect nested archives,
encoded content, fixtures, third-party credits and redistribution terms
separately before publishing anything.
