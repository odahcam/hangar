# 0002: hangar-cli, the command line for everything Hangar does

Came in with PR #33. The rules agreed are in `docs/decisions.md`, "Command line and skills".

## Decided

- **A console program, `hangar-cli`**, beside the app's executable (`core/src/bin/hangar-cli.rs`).
- **One table of commands** (`core/src/commands.rs`): parser, help and routing come from it. A route, body field or menu
  item without a command, or an exception with its reason, fails in debug builds and in the tests.
- **The running app does the work** (`core/src/cli.rs`), over a reply file and the single instance, as `--offer` already
  did. With Hangar closed, the command starts it without its window.
- **A skill that points at the help** (`.claude/skills/hangar-cli/`) and lists no commands.
- The specs in `test-cli/` run the real command against the real app.

## What went wrong or was dropped, and why

- **The app's executable as the command line.** On Windows it is a GUI program: a shell neither waits for it nor gets
  its output. It keeps only `--offer` and `--pair` (`--restore` went with Hangar's restoring of herdr sessions, ADR
  0003).
- **Commands written in the skills**, as `pair-machines` had them. They would have to be kept up by hand with every
  change.
- **Two commands at once with Hangar closed started two apps on macOS.** The single instance plugin looks for a running
  app and only then takes its place. Commands now take turns until the app has the request.
- **On Windows, a command that started the app never ended for whoever read its output.** The app inherited the
  command's output and held it open; the CI step ran into its 15 minute limit. The app no longer inherits it.
- **The app opened its core before knowing it was the only instance.** Every command is a second launch, and would have
  read every transcript first. The core now opens after that check.
- **Specs that passed without proving much.** Mutation (each command, option, confirmation and `--machine` made to do
  nothing, then the code of `cli.rs` and the app's side of it) let through, among others, an answer printed twice and
  commands waiting for each other to the end. Each gap got a spec or a unit test.
- **Mutating the app's `main()`.** It is what isolates a test instance: without it, one wrote a real login item on the
  machine running the suite. Those mutants are left out.

## What went right, and why

- **Reusing the way `--offer` reached the app.** The old flags kept working, and with the app running a command took
  about 0.1 s.
- **Checking the table in debug builds.** The existing suites check it as they run: when #31 came in from `main`, they
  passed without a change to the commands.
- **Running the specs on both systems.** The Windows problem above showed only there.
