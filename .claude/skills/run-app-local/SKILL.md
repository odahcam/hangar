---
name: run-app-local
description: Run a local build of the Hangar desktop app on this Mac for the user to check a change, isolated from the installed app or with remote control on. Use when asked to run or open Hangar locally.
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

`HANGAR_INSTANCE=<letters and digits>` as well lets commands reach it: `target/debug/hangar-cli`, run with the same
variables, talks to that instance and never to the installed app.

The isolated app doesn't note herdr's terminals, nor write the session hooks when it opens. Its accounts are still the
real ones: don't change the herdr switch or the hc path there, nor add, hide, show or remove an account. Each of those
writes the session hooks in, or takes them out of, the accounts' real settings.json, pointing at this build's helper.

## With remote control

Real data and device identity: the user quits the installed Hangar first (one identity, one instance), then
`./target/debug/hangar`. The Keychain asks to Allow (another binary), so the user has to be there.

## Afterwards

Stop it; with remote control, the user reopens the installed app. Delete the data copies: they hold the user's sessions.
