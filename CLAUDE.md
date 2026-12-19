# Hangar

## Positioning

Hangar is sold as the way to reduce the anxiety of working with many Claude Code sessions, making the work lighter and zen. Copy that presents it (the landing page in `cloud/public/`, the README) follows that direction; the landing's lead opens with "Stale session anxiety is no more."

## Tests

Every feature and behavior gets exhaustive e2e specs.

## Decisions

Every understanding and decision agreed in a session goes into `docs/decisions.md` when it's made, and is read before changing what it covers.

## Command line and skills

A change to what Hangar does changes `hangar-cli` and the skills with it, in the same PR:

- The commands are one table, `core/src/commands.rs`: parser, help and routing come from it. A route, body field or
  menu item without a command (or an exception with its reason) fails in debug builds and in the tests. What exists
  only in the page or the window goes in the table by hand.
- A command that ends, removes or opens something up asks for `--yes` (`confirm` in the table).
- Skills send the reader to `hangar-cli help` instead of listing commands.

## Public repository

This repository is public: files, commits, issues, PRs, comments and releases never name the user's clients or their
security rules, nor the user's machines, accounts and paths. Say "a corporate Windows machine", "another machine".

## Merge

A PR is merged only with the user's explicit ok for that PR, after they tested it. A reference to items of a list ("1
e 2") is not that ok.

## CI

- `.github/workflows/ci.yml` runs on pushes to `main`, on PRs and by hand; a branch without a PR runs it with
  `gh workflow run ci.yml --ref <branch>`.
- Jobs: relay, macOS, Windows. Runners are free for this public repo. The macOS job stays: it builds the release's
  `Hangar.zip`, runs `test:build` and the remote control end to end.
- Runner faults, not Hangar's: the macOS job cancelled with no steps run, and "desktop app did not come up" on Windows.
  Run it again.

## Releasing

The install scripts and download links of the landing (`cloud/public/install.sh`, `install.ps1`, `index.html`) pin one release by version and SHA-256. Every release, once its assets are published:

1. `node scripts/release-pin.js vX.Y.Z --from <dir>` pins it, `<dir>` holding the files attached to the release: the digests come from them, and the published assets must match them byte for byte.
2. Commit the change.
3. `npx wrangler deploy` in `cloud/`.

The `Release pin` workflow (`.github/workflows/release-pin.yml`) fails when a release is published and on a daily schedule while the pins don't match the latest release.
