# Agent Chat for Herdr App

Use Terminal and Chat above a Claude or Codex tab to switch views without
leaving the tab. Ctrl+Shift+Space does the same thing.

The kit’s `preview.png` shows Agent Chat in the full Cerebro layout.
The standalone layout omits Matrix.

## What you see

The stock sidebar, tab strip and optional side panels stay in place.
The 39 px bar highlights the active view. Prompts sit on the right and
answers on the left. Messages within 5 minutes from the same speaker share
tighter corners. The window theme sets the colors.

## How it behaves

Chat uses the focused terminal. On split tabs it fills the workspace until
you choose Terminal. Returning to Terminal restores the splits. Each tab
remembers its choice while the layout is open. A different terminal starts
in Terminal. The stock sidebar still reports agent status. Hover over an
answer for Copy. On your own prompts use More then Copy. Select New messages
to jump to the end. Use Ctrl+Shift+P → Choose agent thread for the picker.

## Composer

Choose **+** to attach one file to a remote agent. **Send** uses `hc put`
to copy it to the agent host and includes the resulting path in the prompt.
The smile button inserts emoji. Click the microphone to record, then stop
to put a private Whisper transcript in the draft. Click **×** to cancel.

Dictation needs `arecord` on the desktop and the name of a trusted Herdr
SSH machine in `mods/cerebro-agent/speech-host`. Install the bundled
`cerebro-transcribe.R` as `~/.local/bin/cerebro-transcribe` on that host
with mode 700. It needs stt.api, gpu.ctl and a configured private speech
service. The desktop never receives the service credentials.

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
The kit omits `cerebro-speak`. This optional program must read text from
standard input and write a base64-encoded WAV file to standard output
(24 kHz, mono, 16-bit PCM). Cerebro skips fenced code and splits long
passages. For clipped answers, it reads only the visible excerpt.

## Built from

This is a personal layout derived from Herdr App 0.1.21's main.json.
The original main block and the Chat block share a stack. cerebro-views
uses focused(), agents(), terminals() and layout.select. The agent mod
checks terminalRows(), then exec runs the bundled reader. A separate
chat-observer reads the identified transcript on the agent machine.

## Watch out

This private build targets Linux x86-64. The code runs as the desktop user.
Only install trusted mods. Keep agents on isolated workers. Remote reads
use `hc exec` on the selected host. This layout opens no Matrix room.
Chat includes a composer. In Terminal, **Compose**
shows or hides the same input. The reader uses `hc connect` to check the
thread and foreground process and send the prompt when you press Enter.
Use Ctrl+Enter, Alt+Enter or Shift+Enter for a new line. Check Terminal
before retrying an unconfirmed send. Put Thread ID first in the Codex
status line. Chat opens the most recent page of 120 rows, up to
4,000 characters per row. Scroll to the top for earlier messages. Scroll
down or click **Latest** to return. Update the observer on each agent host
for automatic paging.

## Install and verify

On a compatible Linux x86-64 host with `~/.local/bin` on the Core's PATH,
open Chat and choose **Install on** the named machine if the observer
is missing. This sends both tools over the existing Herdr connection.
Setup refuses conflicts. For manual installation or upgrades, copy
`chat-observer` and `chat-branch` from the kit’s `mods/cerebro-agent/`
to a directory on the agent host’s PATH. Keep both executable. Leave
the desktop copies in place.

Start with a profile that has no cerebro-agent layout or cerebro-* mods.
Copy the layouts and mods folders into the profile, normally
`~/.config/herdr-app`, preserving executable permissions. Merge the keys.json
entry if the shortcut is free. Leave your existing shortcuts intact.
Run herdr-app check on both installed mod folders, then select Agent Chat
with Ctrl+Shift+L. Switch views twice and confirm that the starting tab
and terminal still have focus. Switching layouts restores your old layout.
