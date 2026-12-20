// hangar-cli run beside the app's open window, seen from inside the window. Desktop app only, where it can be driven
// (Windows); test-cli/ covers the same commands on both systems from outside.
const { test, expect } = require("@playwright/test");
const { execFileSync } = require("node:child_process");
const path = require("node:path");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launchApp, APP } = require("./target");

let w, app;
test.beforeEach(() => { w = makeWorld(); });
test.afterEach(async () => { await app?.stop(); app = null; if (w) cleanup(w); w = null; });

test("a command changes what the window shows, and the window itself", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  const instance = "e2e" + path.basename(w.root).replace(/[^A-Za-z0-9]/g, "");
  app = await launchApp(w, { HANGAR_INSTANCE: instance });
  const page = await app.open();
  await expect(page.locator("#list li")).toHaveCount(1);
  const cli = (...args) => JSON.parse(execFileSync(path.join(path.dirname(APP), "hangar-cli.exe"), args, { encoding: "utf8", env: { ...process.env, HANGAR_INSTANCE: instance } }));
  expect(cli("session", "set", s.id, "--status", "done")).toEqual({ ok: true });
  await expect(page.locator("#list li")).toHaveCount(0);
  cli("app", "view", "settings");
  await expect(page.locator("#settings")).toBeVisible();
  cli("app", "minimize");
  await expect.poll(() => app.shown()).toEqual({ visible: true, minimized: true });
  cli("app", "show");
  await expect.poll(() => app.shown()).toEqual({ visible: true, minimized: false });
  cli("app", "hide");
  await expect.poll(async () => (await app.shown()).visible).toBe(false);
  expect(await app.quits(async () => { cli("app", "quit"); })).toBe(0);
});
