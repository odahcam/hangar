---
name: run-app-local
description: Run a local build of the Hangar desktop app on this Mac for the user to check a change, isolated from the installed app or with remote control on, or the core against the real hc to test herdr restore end to end. Use when asked to run or open Hangar locally, or to test herdr restore before a merge.
---

# Running the app locally

`npm run build:app` builds `target/debug/hangar`. `web/` is embedded in it: rebuild after a UI change.

## Isolated (beside the installed app)

```sh
cp -R "$HOME/Library/Application Support/Hangar" <scratch>/data
HANGAR_DATA_DIR=<scratch>/data HANGAR_SECRETS_DIR=<scratch>/secrets HANGAR_WEBVIEW_DATA=<scratch>/webview \
  HANGAR_CLASSIFY_START_MS=86400000 ./target/debug/hangar
```

The user's real sessions over a copy of the app's data. `HANGAR_WEBVIEW_DATA` makes it a test instance: no single
instance and remote control not started (no Keychain prompt, no machines in Settings). `HANGAR_CLASSIFY_START_MS`
keeps done detection (Haiku) from running.

The isolated app leaves herdr alone: a test instance doesn't note or restore herdr terminals.

## herdr restore against the real hc

The core alone, as `hangar-server` (`npm run build:core`), over a throwaway world (`makeWorld` and `addSession` from
`test/helpers.js`), with a throwaway hc terminal:

- `hc run --bg --no-parent --name <name> -- env CLAUDE_BIN=<stand-in claude> zsh -f`, the stand-in a script that stays
  with its arguments (a node shebang with the absolute path: the terminal's PATH has no node).
- `hc label <name> hangar.session=<id> hangar.pid=1` marks it recovered. The installed Hangar's own tick rewrites the
  note of a session it doesn't know: put it back every second while the shell is at its prompt.
- Never `HANGAR_HC` pointing at the real hc: the server's tick acts on every terminal hc lists, dropping the notes of
  the person's sessions it doesn't know, and the button or a login start types into any recovered one. Point it at a
  wrapper that shows only the throwaway terminal (its address in `HC_ONLY`):

  ```sh
  #!/bin/sh
  only=${HC_ONLY:?}
  case "$1" in
    ls) hc ls --json | jq --arg a "$only" '.terminals |= map(select(.address == $a))' ;;
    get|label|send|keys) [ "$2" = "$only" ] || { echo "hc-only: $2 isn't $only" >&2; exit 3; }; exec hc "$@" ;;
    *) echo "hc-only: $1 not allowed" >&2; exit 2 ;;
  esac
  ```

- `HC_ONLY=<address> HANGAR_HC=<wrapper> HANGAR_CLAUDE_DIR=… HANGAR_DATA_DIR=… HANGAR_PORT=0 ./target/debug/hangar-server`;
  `HANGAR_TEST_LOGIN=1` (debug build) stands for a start from the login item. `POST /api/restore-herdr` with header
  `x-hangar: 1` is the button.

Kill the terminals and delete the world afterwards.

## With remote control

Real data and device identity: the user quits the installed Hangar first (one identity, one instance), then
`./target/debug/hangar`. The Keychain asks to Allow (another binary), so the user has to be there.

## Afterwards

Stop it; with remote control, the user reopens the installed app. Delete the data copies: they hold the user's sessions.
