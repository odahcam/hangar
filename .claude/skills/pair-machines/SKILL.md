---
name: pair-machines
description: Pair a machine into the odahcam account's remote control from a command line (hangar-cli), locally or through a remote shell. Use when asked to pair or add a machine for remote control.
---

# Pairing from the command line

Both apps running and signed in to the same odahcam account. The tool is `hangar-cli`: the hangar-cli skill says where
it is, and `hangar-cli help machine` has the commands and what each one does. An installed Hangar from before
`hangar-cli` takes the app's own executable instead, with `--offer` and `--pair`.

1. On a machine already in the account, the command that offers a code prints it and waits for a machine to join with
   it. Run it in the background and read the code from its output.
2. On the machine joining, the command that joins reads the code on stdin. The code never appears in any command line
   (not that command's, not a remote shell's, not `sh -c`/`cmd /c` there): keep it in a variable read from the offer's
   output and feed it with a shell builtin, `printf '%s\n' "$CODE" |` before the command; through a remote shell, the
   same into that shell's own stdin, its command being only the one that joins. Never write the code to a file, a
   commit, a PR or a chat message.
3. On the machine to be controlled: Settings → "Let my other machines control this one", or the command for it
   (`hangar-cli help remote`), which needs the person's yes.
