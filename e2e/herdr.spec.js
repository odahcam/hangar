// herdr terminals that lost their Claude session to a restart: the global Restore button and its outcomes; the herdr
// settings and each account's SessionStart hook.
const { test, expect } = require("@playwright/test");
const fs = require("node:fs");
const path = require("node:path");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv, id;
test.beforeEach(async () => {
  w = makeWorld();
  id = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
});
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

// hc stands in: one recovered terminal until a restore call, which answers `answer` (held until `release` when given);
// restoring on its own is off unless `restoring` says Hangar is at it.
function herdr(answer, { restoring = false, held = null } = {}) {
  const st = { lost: [{ terminal: "t7", session: id }], restoring }, posted = { n: 0 };
  const handler = async ({ method, path }) => {
    if (method === "GET" && path === "/api/herdr") return { json: { available: true, restorable: st.lost, restoring: st.restoring && st.lost.length > 0 } };
    if (method === "POST" && path === "/api/restore-herdr") {
      posted.n++;
      if (held) await held;
      if (!answer.failed.length) st.lost = [];
      return { json: answer };
    }
    return null;
  };
  return { handler, st, posted: () => posted.n };
}
const card = (page) => page.locator("#restoreCard");

test("the sessions herdr lost show in a card that says what it restores, with the button that does", async ({ page }) => {
  let release;
  const held = new Promise((r) => { release = r; });
  const h = herdr({ restored: [{ terminal: "t7", session: id }], failed: [] }, { held });
  await srv.intercept(page, h.handler);
  page = await srv.open(page);
  await expect(card(page)).toBeVisible();
  await expect(card(page).locator(".msg")).toHaveText("1 Claude sessions lost their herdr terminal in a restart. Restoring resumes each one in its own terminal.");
  const b = card(page).getByRole("button", { name: "Restore 1 in herdr" });
  // Not alone on the toolbar's line: the card is a line of its own, above it.
  await expect(page.locator("#toolbar #restoreHerdr")).toHaveCount(0);
  const [c, tb] = [await card(page).boundingBox(), await page.locator("#toolbar").boundingBox()];
  expect(c.y + c.height).toBeLessThanOrEqual(tb.y);
  // Its colors are the project's primary: the border, and the button's background.
  const accent = await page.evaluate(() => { const p = document.createElement("i"); p.style.color = "var(--accent)"; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c; });
  expect(await card(page).evaluate((e) => getComputedStyle(e).borderTopColor)).toBe(accent);
  expect(await b.evaluate((e) => getComputedStyle(e).backgroundColor)).toBe(accent);
  await b.click();
  // While it restores, the card says so and the button can't be pressed again.
  await expect(card(page)).toHaveAttribute("aria-busy", "true");
  await expect(card(page).locator(".msg")).toHaveText("Restoring 1 Claude sessions in the herdr terminals a restart took them from…");
  await expect(card(page).getByRole("button", { name: "Restoring…" })).toBeDisabled();
  release();
  await expect(page.locator("#toast")).toContainText("Sessions restored in herdr");
  expect(h.posted()).toBe(1);
  await expect(card(page)).toBeHidden();
});

// Restoring on its own and the button are one feature (docs/decisions.md): while Hangar restores them, the card says so
// and offers nothing, then goes once they're back.
test("while Hangar restores them on its own, the card says so and offers no button", async ({ page }) => {
  const h = herdr({ restored: [], failed: [] }, { restoring: true });
  await srv.intercept(page, h.handler);
  page = await srv.open(page);
  await expect(card(page)).toBeVisible();
  await expect(card(page)).toHaveAttribute("aria-busy", "true");
  await expect(card(page).locator(".msg")).toHaveText("Restoring 1 Claude sessions in the herdr terminals a restart took them from…");
  await expect(page.locator("#restoreHerdr")).toBeHidden();
  // Restored by the background pass: the card checks again and goes.
  h.st.lost = [];
  await expect(card(page)).toBeHidden({ timeout: 8000 });
  expect(h.posted()).toBe(0);
});

test("the card stays out of Insights and Settings", async ({ page }) => {
  const h = herdr({ restored: [], failed: [] });
  await srv.intercept(page, h.handler);
  page = await srv.open(page);
  await expect(card(page)).toBeVisible();
  await page.locator("#tabs").getByRole("button", { name: "Insights" }).click();
  await expect(card(page)).toBeHidden();
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(card(page)).toBeHidden();
  await page.getByRole("button", { name: "← Back" }).click();
  await page.locator("#tabs").getByRole("button", { name: "Done" }).click();
  await expect(card(page)).toBeVisible();
});

test("a restore that fails says why and keeps the button", async ({ page }) => {
  const h = herdr({ restored: [], failed: [{ terminal: "t7", session: id, error: "unsupported shell fish" }] });
  await srv.intercept(page, h.handler);
  page = await srv.open(page);
  const b = page.locator("#restoreHerdr");
  await b.click();
  await expect(page.locator("#toast .error")).toContainText("1 not restored: unsupported shell fish");
  await expect(b).toHaveText("Restore 1 in herdr");
  await expect(b).toBeEnabled();
});

test("Settings turn herdr off, make restoring wait to be asked and set the hc path", async ({ page }) => {
  const st = { enabled: true, auto: true, hcPath: "", hc: "/u/.local/bin/hc", available: true, restorable: [] }, patches = [];
  await srv.intercept(page, ({ method, path, body }) => {
    if (path !== "/api/herdr") return null;
    if (method === "PATCH") { patches.push(body); Object.assign(st, body, body.hcPath != null ? { hc: body.hcPath || "/u/.local/bin/hc" } : {}); return { json: { ok: true } }; }
    return { json: st };
  });
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await expect(page.locator("#herdrHc")).toHaveText("hc answers at /u/.local/bin/hc");
  await page.locator("#herdrAuto").selectOption("0");
  await expect.poll(() => patches).toEqual([{ auto: false }]);
  await page.locator("#herdrPath").fill("/opt/hc");
  await page.locator("#herdrPath").press("Enter");
  await expect(page.locator("#herdrHc")).toHaveText("hc answers at /opt/hc");
  await page.locator("#herdrOn").uncheck();
  await expect.poll(() => patches.at(-1)).toEqual({ enabled: false });
  await expect(page.locator("#herdrAuto")).toBeDisabled();
  await expect(page.locator("#herdrHc")).toBeHidden();
});

// Against the real core: opened by hand, restoring waits to be asked unless turned on; at login it restores either way.
test("Settings start with restoring only when asked, and say a start at login restores either way", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  await expect(page.locator("#herdrAuto")).toHaveValue("0");
  await expect(page.locator("#herdrLogin")).toHaveText("When Hangar opens at login, right after the computer starts, it resumes them automatically either way.");
});

// The SessionStart hook, per account, against the real core: it lands in the account's own settings.json.
const settingsOf = () => path.join(w.claude, "settings.json");
const hookIn = () => { try { return JSON.parse(fs.readFileSync(settingsOf(), "utf8")).hooks?.SessionStart?.some((g) => g.hooks.some((h) => h.command.includes("--session-start"))) ?? false; } catch { return false; } };
const hookBox = (page) => page.getByRole("checkbox", { name: /SessionStart hook/ });

test("each account offers the SessionStart hook while herdr is on; the box installs and removes it", async ({ page }) => {
  page = await srv.open(page);
  await page.locator("#settingsBtn").click();
  const box = hookBox(page);
  await expect(box).toHaveCount(1);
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
  await expect(panel).not.toContainText("SessionStart");
  await expect(panel).not.toContainText("coming soon");
  const bg = (loc) => loc.evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await bg(page.locator("#herdrPath"))).toBe(await bg(page.getByRole("spinbutton", { name: "Days to keep transcripts" }).first()));
});

test("without hc the button stays away", async ({ page }) => {
  page = await srv.open(page);
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await expect(page.locator("#restoreHerdr")).toBeHidden();
});
