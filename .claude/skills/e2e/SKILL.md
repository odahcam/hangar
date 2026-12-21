---
name: e2e
description: Write, change or run Hangar's UI end-to-end specs (e2e/*.spec.js). Use when adding a UI test, covering a UI bug or state, or running the e2e suites.
---

# UI end-to-end specs

The desktop app is what's used. Specs are the same for both targets; the Playwright project picks one:

- `desktop`: the Tauri app, its WebView2 driven over CDP. Windows only, so locally on macOS it runs in CI.
- `web`: Chrome + `hangar-server`, under the app's CSP. The workaround to run the specs on macOS, where WKWebView
  can't be driven. Not a target of its own.

No skip by target, only by OS feature (e.g. Terminal.app tabs). Commands: `npm run test:e2e` (web),
`npm run test:desktop` (Windows); CI runs both.

## The command line's (test-cli/)

`npm run test:cli` runs the real `hangar-cli` against the real app, on both systems. `makeApp()` (`test-cli/app.js`)
gives each spec a single instance of its own, never the installed app.

- A command sent before the app is up starts another one: wait for `launch()`. To start an app over on the same data,
  let the next command start it (`up = true`) instead of calling `launch()` again.
- After a run, no `target/debug/Hangar` may be left: one that is means a spec started two.
- It needs the relay (`npm ci` in `cloud/`) and fails without it. `test/relay.js` can make a recovery's day pass.
- With the Mac's screen locked no window gets minimized; the spec leaves that part out and says so.
- No spec is skipped: one that makes sense on one system only isn't declared on the other.

## Writing one

- Set up the world (`test/helpers.js`), then `srv = await launch(w)` (`e2e/target.js`) and `page = await srv.open(page)`.
  Always use the page `open` returns: on desktop it's the app's window, not the browser page Playwright hands the spec.
- Stand-ins for the core, the same on both targets, set before or after `open`:
  - `srv.intercept(page, ({ method, path, body }) => ({ status, json }) | null)`: answers any API call; null lets it
    through. Another machine's calls are `path === "/api/cloud/call"` with `body.device/method/path`.
  - `srv.slow(page, ms, prefix)`: calls under `prefix` wait; `0` drops the rules on `prefix`.
  - `srv.fail(page, prefix, error)`: calls under `prefix` fail with `{ error }`.
  - `srv.init(page, fn)`: a script at the start of every document (storage set before the UI reads it). Never
    `page.addInitScript`: on desktop it lands on the wrong page.
- Never point a test world's `HANGAR_HC` at the real `hc`: the world doesn't know the person's sessions, so its Hangar
  drops the notes on their herdr terminals. Use the stand-in, `test/bin/hc.js`.
- A test for a bug must fail without the fix: `git stash push <the fix's files>`, run it, `git stash pop`.
