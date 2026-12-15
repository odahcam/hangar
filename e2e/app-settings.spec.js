// Settings' "Startup and window": Open at Login (the same switch as the menu's and the tray's) and, on Windows, where
// closing and minimizing the window go. The desktop app applies them (login.spec.js); here, what Settings show and save.
const { test, expect } = require("@playwright/test");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv;
test.beforeEach(() => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
});
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

const panel = (page) => page.locator("#settings .panel", { has: page.locator("h2", { hasText: "Startup and window" }) });

test("with a tray, Settings show Open at Login and where closing and minimizing go, and save them", async ({ page }) => {
  srv = await launch(w, { HANGAR_TEST_TRAY: "1" });
  page = await srv.open(page);
  await expect(page.locator("#list li")).toHaveCount(1);
  await page.getByRole("button", { name: "Settings" }).click();
  const p = panel(page);
  await expect(p.getByRole("checkbox")).toHaveCount(3);
  const login = p.getByRole("checkbox", { name: "Open at login" });
  const start = p.getByRole("combobox", { name: "and start" });
  const close = p.getByRole("checkbox", { name: "Closing the window keeps Hangar in the tray" });
  const min = p.getByRole("checkbox", { name: "Minimizing the window puts it in the tray" });
  // Closing keeps Hangar running unless turned off; the others start off. How the login starts it waits for it to be on.
  await expect(login).not.toBeChecked();
  await expect(start).toBeDisabled();
  await expect(start).toHaveValue("tray");
  await expect(start.locator("option")).toHaveText(["in the tray", "with the window minimized", "with the window shown"]);
  await expect(close).toBeChecked();
  await expect(min).not.toBeChecked();
  await login.check();
  await expect(start).toBeEnabled();
  await start.selectOption("minimized");
  await close.uncheck();
  await min.check();
  await expect.poll(async () => (await srv.api("GET", "/api/app")).json).toMatchObject({ openAtLogin: true, loginStart: "minimized", closeToTray: false, minimizeToTray: true });
  await page.reload();
  // The list's load redraws Settings when it's in: Settings opened after it, so a pick isn't redrawn away.
  await expect(page.locator("#list li")).toHaveCount(1);
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(login).toBeChecked();
  await expect(start).toHaveValue("minimized");
  await expect(close).not.toBeChecked();
  await expect(min).toBeChecked();
  await start.selectOption("window");
  await expect.poll(async () => (await srv.api("GET", "/api/app")).json.loginStart).toBe("window");
});

test("without a tray (macOS), only Open at Login", async ({ page }) => {
  test.skip(process.platform === "win32", "Windows always has the tray");
  srv = await launch(w);
  page = await srv.open(page);
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(panel(page).getByRole("checkbox")).toHaveCount(1);
  await expect(panel(page).getByRole("checkbox", { name: "Open at login" })).toBeVisible();
  // No tray to start in: without the window.
  await expect(panel(page).getByRole("combobox", { name: "and start" }).locator("option")).toHaveText(["without the window", "with the window minimized", "with the window shown"]);
});

test("a value that isn't on or off, or a start that isn't one of the three, is refused and changes nothing", async ({ page }) => {
  srv = await launch(w);
  for (const [body, error] of [[{ closeToTray: "yes" }, "closeToTray"], [{ loginStart: "fullscreen" }, "loginStart"], [{ loginStart: "window", openAtLogin: 1 }, "openAtLogin"]]) {
    const r = await srv.api("PATCH", "/api/app", body);
    // The desktop app's refusals all come as one status; the error is what tells them apart.
    expect(r.status).toBeGreaterThanOrEqual(400);
    expect(r.json).toEqual({ error });
  }
  expect((await srv.api("GET", "/api/app")).json).toMatchObject({ loginStart: "tray", closeToTray: true, openAtLogin: false });
});
