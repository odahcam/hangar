// herdr: its settings and each account's session hooks, through which hc brings sessions back after a restart in
// their own terminal (core/src/osc7577.rs). Hangar has nothing to restore by hand: no card, no button.
const { test, expect } = require("@playwright/test");
const fs = require("node:fs");
const path = require("node:path");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv;
test.beforeEach(async () => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
});
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

test("Settings turn herdr off and set the hc path", async ({ page }) => {
  const st = { enabled: true, hcPath: "", hc: "/u/.local/bin/hc", available: true }, patches = [];
  await srv.intercept(page, ({ method, path, body }) => {
    if (path !== "/api/herdr") return null;
    if (method === "PATCH") { patches.push(body); Object.assign(st, body, body.hcPath != null ? { hc: body.hcPath || "/u/.local/bin/hc" } : {}); return { json: { ok: true } }; }
    return { json: st };
  });
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await expect(page.locator("#herdrHc")).toHaveText("hc answers at /u/.local/bin/hc");
  await page.locator("#herdrPath").fill("/opt/hc");
  await page.locator("#herdrPath").press("Enter");
  await expect(page.locator("#herdrHc")).toHaveText("hc answers at /opt/hc");
  await page.locator("#herdrOn").uncheck();
  await expect.poll(() => patches.at(-1)).toEqual({ enabled: false });
  await expect(page.locator("#herdrHc")).toBeHidden();
});

test("nothing to restore by hand: no card, no button, no setting for it", async ({ page }) => {
  page = await srv.open(page);
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await expect(page.locator("#restoreCard, #restoreHerdr")).toHaveCount(0);
  await page.locator("#settingsBtn").click();
  await expect(page.locator("#herdrOn")).toBeVisible();
  await expect(page.locator("#herdrAuto, #herdrLogin")).toHaveCount(0);
});

// The session hooks, per account, against the real core: they land in the account's own settings.json.
const settingsOf = () => path.join(w.claude, "settings.json");
const hookIn = () => {
  try {
    const hooks = JSON.parse(fs.readFileSync(settingsOf(), "utf8")).hooks ?? {};
    const has = (event, flag) => hooks[event]?.some((g) => g.hooks.some((h) => h.command.includes(flag))) ?? false;
    return has("SessionStart", "--session-start") && has("SessionEnd", "--session-end");
  } catch { return false; }
};
const hookBox = (page) => page.getByRole("checkbox", { name: /Session hooks/ });

test("each account offers the session hooks while herdr is on; the box installs and removes them", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  const box = hookBox(page);
  await expect(box).toHaveCount(1);
  await expect(box).toHaveAccessibleName("Session hooks: after a restart, herdr brings this account's sessions back in their own terminal");
  await expect(box).not.toBeChecked();
  await box.check();
  await expect.poll(hookIn).toBe(true);
  await hookBox(page).uncheck();
  await expect.poll(hookIn).toBe(false);
  // herdr off: the hooks go and so does the box; back on, it's offered again, unchecked.
  await hookBox(page).check();
  await expect.poll(hookIn).toBe(true);
  await page.locator("#herdrOn").uncheck();
  await expect.poll(hookIn).toBe(false);
  await expect(hookBox(page)).toHaveCount(0);
  await page.locator("#herdrOn").check();
  await expect(hookBox(page)).not.toBeChecked();
});

test("a hook that can't go into settings.json says why and stays unchecked", async ({ page }) => {
  fs.writeFileSync(settingsOf(), "{ not json");
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await hookBox(page).check();
  await expect(page.locator("#toast .error")).toContainText("settings.json isn't valid JSON");
  await expect(hookBox(page)).not.toBeChecked();
  expect(fs.readFileSync(settingsOf(), "utf8")).toBe("{ not json");
});

test("the herdr panel has no hook option of its own, and its hc path field looks like the other fields", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  const panel = page.locator("#herdrPath").locator("xpath=ancestor::*[contains(@class,'panel')][1]");
  await expect(panel).not.toContainText("Session hooks");
  await expect(panel).not.toContainText("coming soon");
  const bg = (loc) => loc.evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await bg(page.locator("#herdrPath"))).toBe(await bg(page.getByRole("spinbutton", { name: "Days to keep transcripts" }).first()));
});
