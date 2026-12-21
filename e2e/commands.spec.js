// What a command (hangar-cli) changes shows in the window right away, unless the person is typing there. The commands
// themselves are covered by test-cli/; here, what the page does when the app tells it one ran.
const { test, expect } = require("@playwright/test");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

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
