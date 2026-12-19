// What a command (hangar-cli) changes shows in the window right away, unless the person is typing there. The commands
// themselves are covered by test-cli/; here, what the page does when the app tells it one ran.
const { test, expect } = require("@playwright/test");
const { execFileSync } = require("node:child_process");
const path = require("node:path");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch, launchApp, APP } = require("./target");

let w, srv, s;
test.beforeEach(() => {
  w = makeWorld();
  s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
});
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

test("a command's change shows in the list and in Settings", async ({ page }) => {
  srv = await launch(w);
  page = await srv.open(page);
  await expect(page.locator("#list li")).toHaveCount(1);
  await srv.api("PATCH", `/api/session/${s.id}`, { status: "done" });
  await page.evaluate(() => window.commandRan());
  await expect(page.locator("#list li")).toHaveCount(0);
  await page.getByRole("button", { name: "Settings" }).click();
  const login = page.getByRole("checkbox", { name: "Open at login" });
  await expect(login).not.toBeChecked();
  await srv.api("PATCH", "/api/app", { openAtLogin: true });
  await page.evaluate(() => window.commandRan());
  await expect(login).toBeChecked();
});

test("while the person types, a command's change doesn't reload the list under them", async ({ page }) => {
  srv = await launch(w);
  page = await srv.open(page);
  await expect(page.locator("#list li")).toHaveCount(1);
  await page.getByRole("button", { name: "Settings" }).click();
  const folder = page.getByPlaceholder("Path to a Claude Code config folder", { exact: false });
  await folder.fill("/half/typed");
  let lists = 0;
  await srv.intercept(page, ({ method, path }) => { if (method === "GET" && path === "/api/sessions") lists++; return null; });
  await page.evaluate(() => window.commandRan());
  await page.waitForTimeout(500);
  expect(lists).toBe(0);
  await expect(folder).toHaveValue("/half/typed");
});

test("hangar-cli, run beside the open window, changes what it shows", async () => {
  const instance = "e2e" + path.basename(w.root).replace(/[^A-Za-z0-9]/g, "");
  srv = await launchApp(w, { HANGAR_INSTANCE: instance });
  const page = await srv.open();
  await expect(page.locator("#list li")).toHaveCount(1);
  const cli = (...args) => JSON.parse(execFileSync(path.join(path.dirname(APP), "hangar-cli.exe"), args, { encoding: "utf8", env: { ...process.env, HANGAR_INSTANCE: instance } }));
  expect(cli("session", "set", s.id, "--status", "done")).toEqual({ ok: true });
  await expect(page.locator("#list li")).toHaveCount(0);
  cli("app", "view", "settings");
  await expect(page.locator("#settings")).toBeVisible();
  cli("app", "minimize");
  await expect.poll(() => srv.shown()).toEqual({ visible: true, minimized: true });
  cli("app", "show");
  await expect.poll(() => srv.shown()).toEqual({ visible: true, minimized: false });
  cli("app", "hide");
  await expect.poll(async () => (await srv.shown()).visible).toBe(false);
  expect(await srv.quits(async () => { cli("app", "quit"); })).toBe(0);
});
