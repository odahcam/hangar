// herdr: its settings and each account's session hooks, through which hc brings sessions back after a restart in
// their own terminal (core/src/osc7577.rs). Hangar has nothing to restore by hand: no card, no button.
const { test, expect } = require("@playwright/test");
const fs = require("node:fs");
const path = require("node:path");
const { BIN, makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv;
test.beforeEach(async () => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  // The hooks go in only where hc answers.
  const hc = path.join(w.root, "hc.json");
  fs.writeFileSync(hc, "[]");
  srv = await launch(w, { HANGAR_HC: path.join(BIN, "hc.js"), FAKE_HC: hc });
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

// The session hooks follow the herdr switch (docs/decisions.md), against the real core: on, every account's
// settings.json has them; off, none. No switch per account.
const settingsOf = () => path.join(w.claude, "settings.json");
const hookIn = () => {
  try {
    const hooks = JSON.parse(fs.readFileSync(settingsOf(), "utf8")).hooks ?? {};
    const has = (event, flag) => hooks[event]?.some((g) => g.hooks.some((h) => h.command.includes(flag))) ?? false;
    return has("SessionStart", "--session-start") && has("SessionEnd", "--session-end");
  } catch { return false; }
};

test("herdr's switch puts the session hooks in every account and takes them out; it says so", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await expect(page.locator("#herdrHooks")).toHaveText("On, Hangar puts its session hooks in the settings.json of every account that isn't hidden: after a restart, herdr brings each Claude session back in its own terminal.");
  await expect(page.getByRole("checkbox", { name: /hook/i })).toHaveCount(0);
  // The panel is drawn again from the reloaded settings after each change: #herdrHc shows only with herdr on, and until
  // it follows, the box may still show the state before the click.
  const hc = page.locator("#herdrHc");
  await expect(hc).toBeVisible();
  await page.locator("#herdrOn").uncheck();
  await expect.poll(hookIn).toBe(false);
  await expect(hc).toBeHidden();
  await page.locator("#herdrOn").check();
  await expect.poll(hookIn).toBe(true);
  await expect(hc).toBeVisible();
  await page.locator("#herdrOn").uncheck();
  await expect.poll(hookIn).toBe(false);
});

test("a settings.json the hooks can't go into is said, and left as it is", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await page.locator("#herdrOn").uncheck();
  await expect(page.locator("#herdrHc")).toBeHidden();
  fs.writeFileSync(settingsOf(), "{ not json");
  await page.locator("#herdrOn").check();
  await expect(page.locator("#toast .error")).toContainText("settings.json isn't valid JSON");
  expect(fs.readFileSync(settingsOf(), "utf8")).toBe("{ not json");
});

test("the herdr panel's hc path field looks like the other fields", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  const panel = page.locator("#herdrPath").locator("xpath=ancestor::*[contains(@class,'panel')][1]");
  await expect(panel).not.toContainText("coming soon");
  const bg = (loc) => loc.evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await bg(page.locator("#herdrPath"))).toBe(await bg(page.getByRole("spinbutton", { name: "Days to keep transcripts" }).first()));
});
