# 0001: hangar-server speaks HTTP itself

Decided 2026-12-18, merged in #32.

## Decision

`core/src/bin/hangar-server.rs` reads and writes HTTP/1.1 on its own, over `std::net`, with one thread per connection
for as long as it's open. `tiny_http` stays only as a dev-dependency, for the sign-in unit tests
(`core/src/cloud/oauth_tests.rs`). The desktop app doesn't use `hangar-server`: it exists for the test suites and
`npm start`.

## What went wrong

- `tiny_http` 0.12's thread pool counts threads still waking up as idle. Of several connections opened at once and
  kept open, as a browser does, one could be queued with no thread left for it, and its request was never answered.
- It showed as UI specs waiting for a list of sessions that never came, different ones each run, mostly on the Windows
  runner and on `main` too.
- The runner was suspected first. Measured over 9 runs (3 as it was, 3 with Defender turned off, 3 with the temporary
  folder on the other disk), all three had failures or retries, with the CPU and the disk idle while a spec waited.
- Reproduced without a browser, on macOS: with 5 or 6 connections at once, 1 to 3 of 8 rounds left one unanswered.

## What worked

- One thread per connection: no round left a connection unanswered, and 5 of 6 Windows runners passed the web specs
  with no retry. The sixth failed on another cause, the server taking too long to start (see `docs/decisions.md`, the
  database in one commit).
- `test/server.test.js` opens 6 connections at once, over 12 rounds; it fails with the old server.
