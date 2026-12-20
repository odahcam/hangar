# 0001: The command line is one table, and the running app does the work

Status: in PR #33, not merged yet.

What was agreed is in `docs/decisions.md`, "Command line and skills". Here: where each thing lives, and what went wrong
and right on the way.

## What lives where

- `core/src/commands.rs`: the table of commands. Parser, help and routing come from it.
- `core/src/cli.rs`: the command's side and the app's side of a request, over a reply file and the single instance.
- `core/src/bin/hangar-cli.rs`: the program, shipped beside the app's executable.
- `.claude/skills/hangar-cli/`: the skill, which points at `hangar-cli help`.
- `test-cli/`: the specs, the real command against the real app.

## What went wrong

- **The app's executable as the command line.** On Windows it is a GUI program: a shell neither waits for it nor gets
  its output. Hence a console program of its own.
- **Two commands at once with Hangar closed started two apps on macOS.** The single instance plugin looks for a running
  app and only then takes its place. Commands now take turns until the app has the request.
- **On Windows, a command that started the app never ended for whoever read its output.** The app inherited the
  command's output and held it open; the CI step ran into its 15 minute limit. The command's handles are no longer
  inherited.
- **The app opened its core before knowing it was the only instance.** Every command is a second launch, and would have
  read every transcript first. The core opens after that check.

## What went right

- **Reusing the way `--offer` already reached the app.** With the app running, a command took about 0.1 s.
- **Refusing, in debug builds, a route or field without a command.** The existing suites check the table as they run.
  Bringing in `main` with #31 needed no change to the commands, and they confirmed it.
- **Running the specs on both systems.** The Windows problem above showed only there.
