# Hangar

## Positioning

Hangar is sold as the way to reduce the anxiety of working with many Claude Code sessions, making the work lighter and zen. Copy that presents it (the landing page in `cloud/public/`, the README) follows that direction; the landing's lead opens with "Stale session anxiety is no more."

## Tests

Every feature and behavior gets exhaustive e2e specs.

Before a PR goes to the user to test, run yourself everything you can end to end, against the real tools (hc,
herdr-app) with throwaway terminals and data, not only the suites. Hand over only what needs their hands, and say why.

## Decisions

Every understanding and decision agreed in a session goes into `docs/decisions.md` when it's made, and is read before changing what it covers.

An architectural decision (how something is implemented or structured in this repository) also gets an ADR in `docs/adr/`, in the same PR, with its evidence: what went wrong or was dropped and why, and what worked. Its number is reserved first, as `docs/adr/README.md` says. How to work goes here or in a skill, not in an ADR. A proposal not decided yet is an issue.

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

A security analysis (a security problem not fixed yet, how it is reached, the part still to do) never goes into this
repository: not in a file, ADR, commit message, branch name, issue, PR, release or code comment. It goes in a private
draft security advisory on GitHub (Security > Advisories > New draft advisory), seen only by the maintainers. The
problem is fixed first; only then can anything public say what it was. Before writing anything public about a fix,
read it as someone looking for a way in would.

The disclosure check (`scripts/disclosure-check.js`) stops the words such an analysis uses: before every push (the
pre-push hook `npm install` puts in the repository's own hooks folder, for all its worktrees) and in CI
(`.github/workflows/disclosure.yml`, also on a PR's title and body). It catches careless wording, not every way of
saying it: the rule above is what holds. The trailer `Security-disclosure: fixed` passes a commit, and only with the
user's ok for that commit.

## Merge

A PR is merged only with the user's explicit ok for that PR, after they tested it. A reference to items of a list ("1
e 2") is not that ok.

## CI

- `.github/workflows/ci.yml` runs on pushes to `main`, on PRs and by hand; a branch without a PR runs it with
  `gh workflow run ci.yml --ref <branch>`.
- Jobs: relay, macOS, Windows. Runners are free for this public repo. The macOS job stays: it builds the release's
  `Hangar.zip`, runs `test:build` and the remote control end to end.
- Runner fault, not Hangar's: the macOS job cancelled with no steps run. Run it again.
- "desktop app did not come up" on Windows isn't one thing: read what follows it before running it again
  (`docs/decisions.md`, "Core and tests").
- "a failed classification is retried on the next pass" failing is a race in the test, not Hangar's: `test/bin/claude.js`
  logs the call before it reads the verdict, which the spec changes in between. Run it again, until that's fixed.
- UI specs failing on different tests each run aren't to be put down to the runner: run the workflow on `main` to
  compare, and look at the CPU and disk during the wait (docs/adr/0001).

## Releasing

The install scripts and download links of the landing (`cloud/public/install.sh`, `install.ps1`, `index.html`) pin one release by version and SHA-256. Every release, once its assets are published:

1. `node scripts/release-pin.js vX.Y.Z --from <dir>` pins it, `<dir>` holding the files attached to the release: the digests come from them, and the published assets must match them byte for byte.
2. Commit the change.
3. `npx wrangler deploy` in `cloud/`.

The `Release pin` workflow (`.github/workflows/release-pin.yml`) fails when a release is published and on a daily schedule while the pins don't match the latest release.
