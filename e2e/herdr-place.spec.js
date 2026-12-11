// Resume in herdr asks where, every time (docs/decisions.md): a space's new tab, beside one of its tabs, a new space,
// or in the background (herdr-core, no window); with herdr's window closed, it can be opened from the dialog.
const { test, expect } = require("@playwright/test");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

const OPENERS = {
  openers: [{ id: "zsh:herdr", shell: "zsh", app: "herdr" }, { id: "zsh:terminal", shell: "zsh", app: "terminal" }],
  shells: { zsh: { name: "zsh", icon: null } }, apps: { terminal: { name: "Terminal", icon: null }, herdr: { name: "herdr", icon: null } },
  system: "zsh:herdr", preferred: { shell: "", app: "" }, default: "zsh:herdr",
};
const SPACES = [
  { id: "spA", name: "api", active: true, tabs: [{ id: "tbA1", name: "1", active: true }, { id: "tbA2", name: "logs", active: false }] },
  { id: "spB", name: "web", active: false, tabs: [{ id: "tbB1", name: "1", active: true }] },
];

let w, srv, id, resumes, st;
test.beforeEach(async () => {
  w = makeWorld();
  id = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] }).id;
  srv = await launch(w);
});
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

// herdr as the default opener; its places and window as `st` says; every resume recorded.
async function standIn(page, state = {}) {
  st = { app: true, window: true, spaces: SPACES, suggested: "spB", restorable: [], windowOpens: true, ...state };
  resumes = [];
  await srv.intercept(page, ({ method, path, body }) => {
    if (path === "/api/openers") return { json: OPENERS };
    if (path === "/api/herdr") return { json: { enabled: true, auto: true, hcPath: "", hc: "hc", available: true, restorable: st.restorable } };
    if (path.startsWith("/api/herdr-places/")) return { json: st.app && st.window ? { app: true, window: true, spaces: st.spaces, suggested: st.suggested } : { app: st.app, window: false, spaces: [] } };
    if (path === "/api/herdr-window") { if (!st.windowOpens) return { status: 504, json: { error: "herdr_window" } }; st.window = true; return { json: { window: true } }; }
    if (path.startsWith("/api/resume/")) { resumes.push(body); return { json: { opened: true } }; }
    return null;
  });
}
// The session's detail (a click on a line already selected, as after a reload, would close it).
const select = async (page) => {
  const row = page.locator("#list li", { hasText: "Rate limiter" });
  if (!/\bsel\b/.test(await row.getAttribute("class"))) await row.locator(".title").click();
};
const open = async (page) => {
  page = await srv.open(page);
  await select(page);
  return page;
};
// The Resume settling after the last one (the stand-in never shows the session open) goes with a reload.
const again = async (page) => { await page.reload(); await select(page); };
const dialog = (page) => page.getByRole("dialog", { name: "Open in herdr" });

test("Resume in herdr asks where: the spaces, their tabs, a new space and the background, the suggested one picked", async ({ page }) => {
  await standIn(page);
  page = await open(page);
  await page.locator("#resumeBtn").click();
  const d = dialog(page);
  await expect(d).toBeVisible();
  await expect(d.locator("legend")).toHaveText(["api", "web"]);
  await expect(d.getByRole("radio")).toHaveCount(7);
  const api = d.locator("fieldset", { hasText: "api" });
  await expect(api.locator("label")).toHaveText(["New tab", "Beside tab 1", "Beside tab logs"]);
  await expect(d.locator("fieldset", { hasText: "web" }).getByRole("radio", { name: "New tab" })).toBeChecked();
  await expect(d.getByRole("radio", { name: "New space" })).toBeVisible();
  await expect(d.getByRole("radio", { name: /In the background/ })).toBeVisible();
  expect(resumes).toEqual([]);
  await d.getByRole("button", { name: "Open", exact: true }).click();
  await expect(d).toHaveCount(0);
  await expect.poll(() => resumes).toEqual([{ opener: null, herdr: { space: "spB" } }]);
});

test("the place picked goes with Resume: beside a tab, a new space, the background", async ({ page }) => {
  await standIn(page);
  page = await open(page);
  for (const [label, place] of [[/Beside tab logs/, { tab: "tbA2" }], ["New space", { space: null }], [/In the background/, "background"]]) {
    await page.locator("#resumeBtn").click();
    await dialog(page).getByRole("radio", { name: label }).check();
    await dialog(page).getByRole("button", { name: "Open", exact: true }).click();
    await expect.poll(() => resumes.at(-1)).toEqual({ opener: null, herdr: place });
    await again(page);
  }
});

test("cancelling, by its button or Escape, resumes nothing", async ({ page }) => {
  await standIn(page);
  page = await open(page);
  await page.locator("#resumeBtn").click();
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await page.locator("#resumeBtn").click();
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(resumes).toEqual([]);
});

test("with herdr's window closed, the dialog offers the background, or opening the window to choose", async ({ page }) => {
  await standIn(page, { window: false });
  page = await open(page);
  await page.locator("#resumeBtn").click();
  const d = dialog(page);
  await expect(d).toContainText("herdr's window is closed.");
  await expect(d.getByRole("radio", { name: /In the background/ })).toBeChecked();
  await expect(d.locator("legend")).toHaveCount(0);
  await d.getByRole("button", { name: "Open herdr's window to choose" }).click();
  await expect(d.locator("legend")).toHaveText(["api", "web"]);
  await expect(d.getByRole("radio", { name: "New tab" }).last()).toBeChecked();
  await d.getByRole("radio", { name: "New tab" }).first().check();
  await d.getByRole("button", { name: "Open", exact: true }).click();
  await expect.poll(() => resumes).toEqual([{ opener: null, herdr: { space: "spA" } }]);
});

test("a window that doesn't come up is said, and the background is still there", async ({ page }) => {
  await standIn(page, { window: false, windowOpens: false });
  page = await open(page);
  await page.locator("#resumeBtn").click();
  await dialog(page).getByRole("button", { name: "Open herdr's window to choose" }).click();
  await expect(page.locator("#toast")).toContainText("herdr's window isn't open");
  await expect(dialog(page).getByRole("button", { name: "Open herdr's window to choose" })).toBeEnabled();
  await dialog(page).getByRole("button", { name: "Open", exact: true }).click();
  await expect.poll(() => resumes).toEqual([{ opener: null, herdr: "background" }]);
});

test("without herdr's app there is nothing to choose: it resumes in the background", async ({ page }) => {
  await standIn(page, { app: false });
  page = await open(page);
  await page.locator("#resumeBtn").click();
  await expect.poll(() => resumes).toEqual([{ opener: null, herdr: "background" }]);
  await expect(dialog(page)).toHaveCount(0);
});

test("with no space of this machine, a new space is picked", async ({ page }) => {
  await standIn(page, { spaces: [], suggested: null });
  page = await open(page);
  await page.locator("#resumeBtn").click();
  await expect(dialog(page).getByRole("radio", { name: "New space" })).toBeChecked();
});

test("another terminal asks nothing; a session going back into the herdr terminal that lost it neither", async ({ page }) => {
  await standIn(page, { restorable: [] });
  page = await open(page);
  await page.locator("#resumeMore").click();
  await page.getByRole("menuitem", { name: "zsh · Terminal" }).click();
  await expect.poll(() => resumes).toEqual([{ opener: "zsh:terminal" }]);
  await expect(dialog(page)).toHaveCount(0);
  st.restorable = [{ terminal: "t4", session: id }];
  await again(page);
  await expect(page.locator("#restoreHerdr")).toBeVisible();
  await page.locator("#resumeBtn").click();
  await expect.poll(() => resumes.length).toBe(2);
  expect(resumes[1]).toBe(null);
  await expect(dialog(page)).toHaveCount(0);
});
