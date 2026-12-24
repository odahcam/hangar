// Reaching the desktop app's webview over the DevTools protocol, for target.js. Apart from it so it can be tried on any
// system against Chrome (webview.spec.js): the app's own webview only speaks the protocol on Windows.
const { chromium } = require("@playwright/test");
const fs = require("node:fs");
const path = require("node:path");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const inTime = (p, ms) => Promise.race([p, sleep(ms).then(() => { throw new Error(`no answer in ${ms} ms`); })]);

// The file the webview writes its DevTools port to, in its profile, and the one it holds while it runs.
const portFile = (profile) => path.join(profile, "EBWebView", "DevToolsActivePort");
const lockFile = (profile) => path.join(profile, "EBWebView", "lockfile");

// Before an app starts on a profile another one just left: waits for the last webview to let go of it (started sooner,
// the new app can fail with "The requested resource is in use" and exit), and drops the port it left written, which
// would be tried as the new one's. False when the profile was still held after `timeout`.
async function released(profile, timeout = 10000) {
  const end = Date.now() + timeout;
  while (fs.existsSync(lockFile(profile)) && Date.now() < end) await sleep(100);
  fs.rmSync(portFile(profile), { force: true });
  return !fs.existsSync(lockFile(profile));
}

// What the DevTools server on `port` says it has, for the error.
async function targets(port) {
  if (!port) return "";
  try {
    const list = await inTime(fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json()), 2000);
    return `\ntargets on port ${port}: ${list.map((x) => `${x.type} ${x.url}`).join(", ") || "(none)"}`;
  } catch (e) { return `\ntargets on port ${port}: ${e.message}`; }
}

// Connects to the webview of `profile` and finds the page `wanted` picks: { browser, page }. A connection that doesn't
// answer, or doesn't show the page, is dropped for a new one until `timeout`; then the error says how far it got.
// `alive` tells whether the app still runs.
async function attach(profile, wanted, { alive = () => true, timeout = 40000, connect = 5000, show = 8000 } = {}) {
  const start = Date.now(), left = () => start + timeout - Date.now();
  let got = "no DevTools port written", port = "", tries = 0;
  while (left() > 0) {
    if (!alive()) throw new Error("it exited before its webview came up");
    try { port = fs.readFileSync(portFile(profile), "utf8").split("\n")[0].trim(); } catch {}
    if (!port) { await sleep(250); continue; }
    // Too little time for another connection: its timeout would hide what the ones before it found.
    if (tries && left() < 500) break;
    tries++;
    let browser;
    try { browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: Math.max(1, Math.min(connect, left())) }); } catch (e) {
      got = `port ${port} didn't take a connection: ${e.message.split("\n")[0]}`;
      await sleep(250);
      continue;
    }
    const pages = () => browser.contexts().flatMap((c) => c.pages());
    const until = Date.now() + Math.min(show, left());
    do {
      const page = pages().find(wanted);
      if (page) {
        try {
          await page.waitForLoadState("load", { timeout: Math.max(1, left()) });
          return { browser, page };
        } catch (e) { got = `the page didn't load: ${e.message.split("\n")[0]}`; break; }
      }
      got = `connected, without the app's page among: ${pages().map((p) => p.url()).join(", ") || "(none)"}`;
      await sleep(100);
    } while (alive() && Date.now() < until);
    // Only this connection: the webview goes on.
    await inTime(browser.close(), 2000).catch(() => {});
  }
  throw new Error(`${got} (${tries} connections in ${Math.round((Date.now() - start) / 1000)} s)${await targets(port)}`);
}

module.exports = { attach, released, portFile, lockFile };
