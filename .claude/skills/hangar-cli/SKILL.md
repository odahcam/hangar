---
name: hangar-cli
description: Control Hangar from the command line — its sessions, accounts, done detection, herdr, machines, settings and window, here or on another machine of the account. Use when asked to do or look up anything that Hangar does.
---

# Hangar from the command line

`hangar-cli` does everything the app does; the running app does the work. It ships beside the app:

- macOS: `/Applications/Hangar.app/Contents/MacOS/hangar-cli`
- Windows: `%LOCALAPPDATA%\Hangar\hangar-cli.exe`
- A local build: `target/debug/hangar-cli` (it talks to the installed app when that one is running; to an isolated
  instance, see the run-app-local skill)

The commands change with Hangar, so they aren't listed here. Find the one you need in its own help:

1. `hangar-cli help` lists the commands, with a mark on the ones that ask for `--yes` and the ones that work on
   another machine.
2. `hangar-cli help <command>` has its arguments. `hangar-cli help --json` is the whole table for a program.

Commands answer in JSON.

## What needs the person

A command that ends, removes or opens something up refuses to run (exit code 3) and says what it would do. Tell the
person that, with the name of the session, account or machine it is about, and wait for their yes; only then run it
again with `--yes`. Never add `--yes` beforehand, and one yes covers one command.

A pairing code is a secret: the pair-machines skill says how it travels.
