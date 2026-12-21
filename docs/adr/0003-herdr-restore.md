# 0003: Restoring herdr sessions after a restart

Decided 2026-12-20.

## Decision

A Claude session in a herdr terminal comes back after a restart in the same terminal, brought back by hc itself.

- The account's session hooks (`core/src/hook.rs`) run `hangar-resume`. They follow the herdr integration's switch: on,
  every account that isn't hidden has them, where hc answers; off, none. `Hangar::sync_hooks` writes them when Hangar
  opens (tried until hc answers) and when the switch, the hc path or an account changes. On SessionStart it tells
  the terminal the command that resumes the session: the resume helper with the session's id and account, in the
  session's folder (`core/src/osc7577.rs`). On SessionEnd, when the person quits (`/exit`, a logout), it clears that;
  any other end leaves it.
- The message follows the Program Resume Protocol (OSC 7577, revision 0.6): `key=value` pairs, `argv` and `cwd` in
  base64, signed with the SHA-256 of the body and the terminal's `OSC7577_TOKEN`. hc keeps a terminal's last report and,
  when it recovers the terminal, runs that command in it.
- Claude Code runs hooks without a controlling terminal, so the message goes to the terminal device of the claude
  process the hook runs under: the nearest ancestor Claude Code noted for the session in `sessions/<pid>.json`.
- Hangar types nothing into any terminal: no restore button, card, setting, `Hangar --restore` or relay route. It keeps
  its notes on the terminals (which session runs where) to show a running session and to suggest where to open one.

## What we didn't use

Typing the resume line into the shell hc brings back in place of the program: hc recovers a terminal with a fresh
shell when no resume command was reported, and Hangar used to type `claude --resume` into it. That path is gone.

Writing the hooks into every account on each 15 s pass: it reached accounts the person had hidden and machines with no
herdr, and put back within seconds hooks taken out by hand.

## What worked

- In a throwaway hc core (`HC_SESSION`), a program that reported its command came back running it, in the same
  terminal and folder, after the core stopped and started again.
- With the real Claude Code and these hooks (passed with `--settings`, nothing written to the account), a session with
  one message came back as `claude --resume <id>` in the same terminal, with the conversation in it, after the core and
  its terminal holder were killed and the core started again.
- A session ended by quitting came back as a plain shell; one ended any other way came back resumed.
- After a real restart of a Mac, with the hooks in the accounts, hc brought the session back in the same terminal with
  its conversation.

## What went wrong on the way

- In that restart the installed v0.6.1, which still types, ran beside the hooks: hc took 13 s to have claude up, and in
  that time v0.6.1 typed its line, which ended up unsent in claude's prompt.
- Writing to `/dev/tty` from the hook: Claude Code starts hooks without a controlling terminal, so nothing reached hc.
  Writing to the claude process's own terminal device did.
- `hc server stop` is an orderly stop: claude exits with code 1 on the hangup, which hc counts as an ordinary exit and
  doesn't recover. A crash of the core, as a restart of the computer is, recovers it.
