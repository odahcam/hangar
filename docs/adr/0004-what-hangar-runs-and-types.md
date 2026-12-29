# 0004: Which binaries Hangar runs, and what it types into a terminal app's shell

Status: accepted.

## Decision

- **Binaries found in the PATH** (`hc`, like `claude` before it) come from its absolute entries only. The SessionStart
  hook runs in the session's repository, where a relative entry (`.`, `bin`) would pick a binary from the repository.
  (PR #31.)
- **The hc path set in Settings** has to be rooted. A relative path, or `~`, which nothing expands, would be looked up
  from wherever hc is called. (PR #31.)
- **Terminal and iTerm2 type nothing quoted.** The resume line goes into a script of Hangar's own, run by `/bin/sh`,
  which holds the quoting: a cd into the session's folder, then the line. The script lives in a folder private to the
  person (`$TMPDIR/hangar-<uid>`, mode 0700, checked to be theirs and not a link), is made only of characters every
  shell reads as they are (letters, digits, `/._-`) in its path, and removes itself as it starts. Terminal types that
  path; iTerm2 gets it as the window's command. With the login shell, the script ends in it (`exec <login shell> -l`);
  with another shell, it runs that shell's line as before.

## Evidence

What went wrong:

- A line quoted for POSIX shells (`'it'\''s'`), typed into the shell a window opens with: that shell may not be the one
  picked (fish set in iTerm2's profile, or in Terminal's "Shells open with"), and fish reads `\'` inside single quotes as
  an escape, so a folder holding it ended the quote and the rest ran as a command.
- Refusing a folder or argument with `'`, `\` or `!` there (PR #31) held for fish and csh only, and left those folders
  unable to open.
- The hook ran a bare `hc` from the PATH in the session's repository.

What worked: the script's path typed into tcsh, csh, zsh, ksh, dash and bash (interactive) for a session whose folder
holds `'`, `\` and `!` (`it's a \ b! dir`), with Hangar's own script for the login shell and for another shell: claude
started in that folder with `--resume` and the session's id every time, and the script was gone after.
