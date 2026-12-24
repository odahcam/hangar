// How target.js reaches the desktop app's webview, against Chrome standing in for it: the same protocol and the same
// port file, on every system.
const { test, expect, chromium } = require("@playwright/test");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { attach, released, portFile, lockFile } = require("./webview");

const APP = "data:text/html,<title>app</title>";
const isApp = (p) => p.url() === APP;
let profile, chrome, mute;

test.beforeEach(() => {
  profile = fs.mkdtempSync(path.join(os.tmpdir(), "hangar-webview-"));
  fs.mkdirSync(path.join(profile, "EBWebView"));
});
test.afterEach(async () => {
  await chrome?.close(); chrome = null;
  mute?.close(); mute = null;
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 });
});

// Chrome on that profile, writing its port where a webview does.
async function start(url) {
  chrome = await chromium.launchPersistentContext(path.join(profile, "EBWebView"), { channel: "chrome", headless: true, args: ["--remote-debugging-port=0"] });
  if (url) await chrome.pages()[0].goto(url);
}
// A port that takes connections and never answers.
async function silent() {
  const held = new Set();
  const server = net.createServer((s) => { held.add(s); s.on("error", () => {}); }).listen(0, "127.0.0.1");
  await new Promise((r) => server.once("listening", r));
  mute = { close() { for (const s of held) s.destroy(); server.close(); } };
  return server.address().port;
}

test("the app's page is found", async () => {
  await start(APP);
  const { browser, page } = await attach(profile, isApp);
  expect(await page.title()).toBe("app");
  await browser.close();
  // Letting go of the connection leaves the webview running.
  expect(chrome.pages()[0].url()).toBe(APP);
});

test("a page that comes later is found, also past the time one connection is given", async () => {
  await start();
  setTimeout(() => chrome.pages()[0].goto(APP).catch(() => {}), 1500);
  const { browser, page } = await attach(profile, isApp, { show: 400 });
  expect(await page.title()).toBe("app");
  await browser.close();
});

test("a port that never answers is dropped for the one written after it", async () => {
  const port = await silent();
  fs.writeFileSync(portFile(profile), `${port}\n`);
  const found = attach(profile, isApp, { connect: 500 });
  await new Promise((r) => setTimeout(r, 1200));
  await start(APP);
  const { browser, page } = await found;
  expect(await page.title()).toBe("app");
  await browser.close();
});

test("a webview that never shows the app says how far it got", async () => {
  await expect(attach(profile, isApp, { timeout: 600 })).rejects.toThrow(/^no DevTools port written \(0 connections/);

  fs.writeFileSync(portFile(profile), `${await silent()}\n`);
  await expect(attach(profile, isApp, { timeout: 1500, connect: 500 })).rejects.toThrow(/didn't take a connection.*\n?.*targets on port \d+: no answer/s);
  fs.rmSync(portFile(profile));

  await start("data:text/html,other");
  await expect(attach(profile, isApp, { timeout: 2500, show: 800 })).rejects.toThrow(/without the app's page among: data:text\/html,other \([2-9] connections.*page data:text\/html,other/s);
});

test("an app that exits is said at once", async () => {
  const at = Date.now();
  await expect(attach(profile, isApp, { alive: () => Date.now() - at < 500 })).rejects.toThrow("it exited before its webview came up");
  expect(Date.now() - at).toBeLessThan(3000);
});

test("a profile is waited for until its webview lets go, and the port it left is dropped", async () => {
  fs.writeFileSync(portFile(profile), "1234\n");
  // Nothing holds it: at once.
  expect(await released(profile)).toBe(true);
  expect(fs.existsSync(portFile(profile))).toBe(false);

  fs.writeFileSync(lockFile(profile), "");
  setTimeout(() => fs.rmSync(lockFile(profile)), 700);
  const at = Date.now();
  expect(await released(profile)).toBe(true);
  expect(Date.now() - at).toBeGreaterThanOrEqual(600);

  // Never let go: said, not waited for forever.
  fs.writeFileSync(lockFile(profile), "");
  expect(await released(profile, 300)).toBe(false);
});
