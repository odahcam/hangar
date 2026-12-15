// The UI showing another machine's sessions: the relay and that machine are stood in for at the core's boundary
// (/api/cloud*, see target.js), so this runs on either target; test/cloud.test.js covers the real path.
const { test, expect } = require("@playwright/test");
const { DARWIN, makeWorld, addSession, addLive, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv;
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

// The account's machines (this one, then `others`), remote control off here, and calls to another machine answered by
// `call(device, method, path)`, or else by this test's world as if it were that machine.
function machines(others, call) {
  return srv.intercept(null, async ({ path, body }) => {
    if (path === "/api/cloud") return { json: { link: { state: "online" }, trust: { state: "member" },
      machines: [{ device: "me-device", me: true, online: true }, ...others.map((device) => ({ device, me: false, online: true }))] } };
    if (path === "/api/remote") return { json: { enabled: false, log: [], reads: [], denied: [] } };
    if (path !== "/api/cloud/call") return null;
    const a = await call(body.device, body.method, body.path, body.body);
    if (a) return a;
    // The page keeps polling after the test, while afterEach stops the core: those calls just fail.
    try { const res = await srv.api(body.method, body.path); return { status: res.status, json: res.json }; }
    catch { return { status: 500, json: { error: "stopped" } }; }
  });
}

test("resuming a session of another machine says where it opens, and confirms it", async ({ page }) => {
  w = makeWorld();
  const closed = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  const open = addSession(w, { cwd: "/w/acme/web", agentName: "Checkout redesign", turns: [{ user: "ship it" }] });
  addLive(w, open);
  srv = await launch(w);
  const calls = [];
  // The other machine answers from this test's world: its sessions, and an accepted resume.
  await machines(["studio-device"], (device, method, path) => {
    calls.push(`${method} ${path}`);
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path.startsWith("/api/resume/")) return { json: { ok: true } };
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);

  const row = (title) => page.locator("#list li", { has: page.locator(".title", { hasText: title }) });
  await row("Rate limiter").locator(".title").click();
  const resume = page.locator("#detail").getByRole("button", { name: "Resume on Studio" });
  await resume.click();
  await expect(page.locator("#toast")).toHaveText("Opened on Studio");
  expect(calls).toContain(`POST /api/resume/${closed.id}`);

  // A running session can be brought forward where its terminal is known; on Windows the stand-in process here
  // has no console window, so the button isn't offered at all.
  if (!DARWIN) return;
  await row("Checkout redesign").locator(".title").click();
  await expect(page.locator("#detail").getByRole("button", { name: "Bring forward on Studio" })).toBeVisible();
  await expect(page.locator("#detail").getByRole("button", { name: "Go to terminal" })).toHaveCount(0);
});

// Another machine's openers, as its Hangar lists them: Resume opens with its default, the menu has its others.
const studioOpeners = {
  openers: [{ id: "pwsh:wt", shell: "pwsh", app: "wt" }, { id: "cmd:wt", shell: "cmd", app: "wt" }, { id: "pwsh:herdr", shell: "pwsh", app: "herdr" }],
  shells: { pwsh: { name: "PowerShell", icon: "" }, cmd: { name: "Command Prompt", icon: "" } },
  apps: { wt: { name: "Windows Terminal", icon: "" }, herdr: { name: "herdr", icon: "" } },
  system: "pwsh:wt", preferred: { shell: "", app: "" }, default: "pwsh:wt",
};

test("another machine's session resumes with that machine's openers: its default, or one from its menu", async ({ page }) => {
  w = makeWorld();
  const s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  const resumes = [];
  await machines(["studio-device"], (device, method, path, body) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/openers") return { json: studioOpeners };
    if (path.startsWith("/api/resume/")) { resumes.push([device, path, body]); return { json: { opened: true } }; }
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);
  await page.locator("#list li .title", { hasText: "Rate limiter" }).click();
  const main = page.locator("#resumeBtn");
  await expect(main).toHaveText("Resume on Studio");
  await expect(main).toHaveAttribute("title", "PowerShell · Windows Terminal");
  await page.locator("#resumeMore").click();
  await expect(page.locator(".menu [role=menuitem]")).toHaveText(["Command Prompt · Windows Terminal", "PowerShell · herdr"]);
  await page.locator(".menu [role=menuitem]", { hasText: "Command Prompt · Windows Terminal" }).click();
  await expect(page.locator("#toast")).toHaveText("Opened on Studio");
  expect(resumes).toEqual([["studio-device", `/api/resume/${s.id}`, { opener: "cmd:wt" }]]);
  await page.locator("#resumeBtn").click();
  await expect.poll(() => resumes.length).toBe(2);
  expect(resumes[1][2]).toBe(null);
});

test("Resume in another machine's herdr asks where among that machine's spaces, and opens its window from here", async ({ page }) => {
  w = makeWorld();
  const s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  let window = false;
  const asked = [];
  await machines(["studio-device"], (device, method, path, body) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/openers") return { json: studioOpeners };
    if (path.startsWith("/api/herdr-places/")) { asked.push(`${device} ${path}`); return { json: window ? { app: true, window: true, suggested: "spS", spaces: [{ id: "spS", name: "studio-api", active: true, tabs: [{ id: "tbS", name: "1", active: true }] }] } : { app: true, window: false, spaces: [] } }; }
    if (path === "/api/herdr-window") { asked.push(`${device} ${path}`); window = true; return { json: { window: true } }; }
    if (path.startsWith("/api/resume/")) { asked.push(`${device} ${path} ${JSON.stringify(body)}`); return { json: { opened: true } }; }
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);
  await page.locator("#list li .title", { hasText: "Rate limiter" }).click();
  await page.locator("#resumeMore").click();
  await page.locator(".menu [role=menuitem]", { hasText: "PowerShell · herdr" }).click();
  const d = page.getByRole("dialog", { name: "Open in herdr" });
  await expect(d).toContainText("herdr's window is closed.");
  await d.getByRole("button", { name: "Open herdr's window to choose" }).click();
  await expect(d.locator("legend")).toHaveText(["studio-api"]);
  await d.getByRole("radio", { name: "Beside tab 1" }).check();
  await d.getByRole("button", { name: "Open", exact: true }).click();
  await expect(page.locator("#toast")).toHaveText("Opened on Studio");
  expect(asked).toEqual([`studio-device /api/herdr-places/${s.id}`, "studio-device /api/herdr-window", `studio-device /api/herdr-places/${s.id}`,
    `studio-device /api/resume/${s.id} ${JSON.stringify({ opener: "pwsh:herdr", herdr: { tab: "tbS" } })}`]);
});

test("another machine's openers are checked: one naming an unknown shell or app is left out, an icon that isn't a data: image dropped", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  const odd = { ...studioOpeners,
    openers: [...studioOpeners.openers, { id: "zsh:wt", shell: "zsh", app: "wt" }, { id: "pwsh:kitty", shell: "pwsh", app: "kitty" }],
    shells: { ...studioOpeners.shells, pwsh: { name: "PowerShell", icon: "https://example.com/x.png" } } };
  await machines(["studio-device"], (device, method, path) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/openers") return { json: odd };
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);
  await page.locator("#list li .title", { hasText: "Rate limiter" }).click();
  await expect(page.locator("#resumeBtn")).toHaveText("Resume on Studio");
  await page.locator("#resumeMore").click();
  await expect(page.locator(".menu [role=menuitem]")).toHaveText(["Command Prompt · Windows Terminal", "PowerShell · herdr"]);
  await expect(page.locator("img[src^='http']")).toHaveCount(0);
});

test("another machine's herdr terminals are restored by that machine, and this one's stay off its screen", async ({ page }) => {
  w = makeWorld();
  const s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  let lost = [{ terminal: "t7", session: s.id }];
  const restores = [];
  await machines(["studio-device"], (device, method, path) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/herdr") return { json: { enabled: true, available: true, restorable: lost } };
    if (path === "/api/restore-herdr") { restores.push(device); const r = lost; lost = []; return { json: { restored: r, failed: [] } }; }
  });
  page = await srv.open(page);
  // This machine has none.
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await expect(page.locator("#restoreHerdr")).toBeHidden();
  await page.locator("#machine").selectOption("studio-device");
  const b = page.locator("#restoreHerdr");
  await expect(b).toHaveText("Restore 1 in herdr");
  await b.click();
  await expect(page.locator("#toast")).toContainText("Sessions restored in herdr");
  expect(restores).toEqual(["studio-device"]);
  await expect(b).toBeHidden();
  // Back on this machine, the other's terminals don't follow.
  lost = [{ terminal: "t8", session: s.id }];
  await page.locator("#remoteBack").click();
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await expect(b).toBeHidden();
});

test("the openers of the machine left behind never show on the next one's sessions", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  let release;
  const held = new Promise((r) => { release = r; });
  await machines(["studio-device"], async (device, method, path) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    // The other machine's openers come late, after the switch back.
    // Named apart from any machine's own (a Windows runner's default is PowerShell · Windows Terminal too).
    if (path === "/api/openers") { await held; return { json: { ...studioOpeners, shells: { ...studioOpeners.shells, pwsh: { name: "Studio Shell", icon: "" } } } }; }
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);
  await page.locator("#list li .title", { hasText: "Rate limiter" }).click();
  await page.locator("#remoteBack").click();
  await page.locator("#list li .title", { hasText: "Rate limiter" }).click();
  await expect(page.locator("#resumeBtn")).toHaveText("Resume");
  const local = await page.locator("#resumeBtn").getAttribute("title");
  release();
  await page.waitForTimeout(500);
  await expect(page.locator("#resumeBtn")).toHaveAttribute("title", local);
  expect(local).not.toBe("Studio Shell · Windows Terminal");
});

// Settings are this machine's whichever machine is picked (docs/decisions.md): the same panels as normally, read and
// saved here, nothing of the machine picked.
test("with another machine picked, Settings show and save this machine's, as they do normally", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  await srv.api("PATCH", "/api/account", { dir: w.claude, name: "team" });
  const calls = [];
  await machines(["studio-device"], (device, method, path) => {
    calls.push(`${method} ${path}`);
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/accounts") return { json: [{ dir: "/studio/.claude", name: "Studio account", color: "#2b7bd6", cleanupDays: 30, cleanupSet: false, sessionStartHook: false }] };
    if (path === "/api/openers") return { json: { ...studioOpeners, shells: { ...studioOpeners.shells, pwsh: { name: "Studio Shell", icon: "" } } } };
    if (path === "/api/herdr") return { json: { enabled: true, available: true, restorable: [] } };
  });
  page = await srv.open(page);
  await page.getByRole("button", { name: "Settings" }).click();
  // Openers, herdr and the app's own settings come after the list: Settings as normal once they're in.
  await expect(page.locator("#herdrOn")).toBeVisible();
  await expect(page.locator("#appPicker")).toBeVisible();
  await expect(page.locator("#openAtLogin")).toBeVisible();
  const normal = await page.locator("#settings .panel > h2").allTextContents();
  await page.getByRole("button", { name: "← Back" }).click();

  await page.locator("#machine").selectOption("studio-device");
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await page.getByRole("button", { name: "Settings" }).click();
  const settings = page.locator("#settings");
  await expect(page.getByRole("textbox", { name: "Account name" })).toHaveValue("team");
  await expect(settings.locator(".panel > h2")).toHaveText(normal);
  expect(normal.join("|")).toMatch(/^Accounts.*\|Done detection.*\|herdr/);
  // Studio is named only in the machines' list, as normally.
  await expect(settings).not.toContainText("Studio account");
  await expect(settings).not.toContainText("/studio/");
  await expect(settings).not.toContainText("Studio Shell");
  await expect(page.locator(".accts .meta").first()).toHaveText("1 sessions · 1 pending · 0 open");

  await page.getByRole("combobox", { name: "Use the Claude login of" }).selectOption({ label: "team" });
  await expect.poll(async () => (await srv.api("GET", "/api/classifier")).json.account).toBe(w.claude);
  const name = page.getByRole("textbox", { name: "Account name" });
  await name.fill("Team");
  await name.press("Enter");
  await expect.poll(async () => (await srv.api("GET", "/api/accounts")).json[0].name).toBe("Team");
  expect(calls.filter((c) => !c.startsWith("GET "))).toEqual([]);
  // Still Studio's sessions behind Settings.
  await page.getByRole("button", { name: "← Back" }).click();
  await expect(page.locator("#remoteBanner")).toContainText("Studio");
});

// The machine switch scopes the tabs, not the app: it sits beside them, and Settings, which it doesn't change, don't
// show it.
test("the machine switch is beside the tabs, not on top, and away in Settings", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  await machines(["studio-device"], (device, method, path) => { if (path === "/api/machine") return { json: { name: "Studio" } }; });
  page = await srv.open(page);
  const sw = page.getByRole("combobox", { name: "Machine" });
  await expect(sw).toBeVisible();
  await expect(page.locator("#tabs #machine")).toHaveCount(1);
  await expect(page.locator("#tabs > *").last()).toHaveId("machine");
  await expect(page.locator("header #machine")).toHaveCount(0);
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(sw).toBeHidden();
  await page.getByRole("button", { name: "← Back" }).click();
  await expect(sw).toBeVisible();
});

// A machine joins the account, not another machine (docs/decisions.md): the card says what its machines are, and the
// button where the code goes; a machine not in the account yet is told the button's name.
test("Your machines says machines join the account, and where the code is typed", async ({ page }) => {
  w = makeWorld();
  srv = await launch(w);
  let trust = "member", offers = 0;
  await srv.intercept(null, ({ path }) => {
    if (path === "/api/cloud") return { json: { link: { state: "online" }, trust: { state: trust }, device: "me-device", account: "acct-123456789",
      machines: [{ device: "me-device", me: true, online: true }], offer: offers ? "ABC123" : null } };
    if (path === "/api/remote") return { json: { enabled: false, log: [], reads: [], denied: [] } };
    if (path === "/api/cloud/offer") { offers++; return { json: { ok: true } }; }
    return null;
  });
  page = await srv.open(page);
  await page.getByRole("button", { name: "Settings" }).click();
  const card = page.locator("#settings .panel", { has: page.locator("h2", { hasText: "Your machines" }) });
  await expect(card.locator("h2 small")).toHaveText("the machines in your odahcam account: each one sees and controls Hangar on all the others");
  await expect(card).toContainText("odahcam account acct-123");
  await expect(card).toContainText("Gives a code to type on the new machine, under Settings › Your machines.");
  await card.getByRole("button", { name: "Add a machine to the account" }).click();
  await expect(card.locator(".warn-box strong")).toHaveText("ABC-123");
  expect(offers).toBe(1);

  trust = "not_paired";
  await expect(card).toContainText("choose Add a machine to the account on one of them and type its code here", { timeout: 5000 });
  await expect(card.getByRole("textbox", { name: "Code" })).toBeVisible();
  await expect(card.getByRole("button", { name: "Add a machine to the account" })).toHaveCount(0);
});

// Picking another machine empties the list at once and says whose sessions are coming: nothing of the machine left
// stays on screen while the next one answers. The bar on top names the machine and leads back.
test("switching machines shows the next one loading, never the last one's sessions", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  // Studio's list is this world's under other titles, and only comes once the test lets it.
  let release;
  const held = new Promise((r) => { release = r; });
  await machines(["studio-device"], async (device, method, path) => {
    if (path === "/api/machine") return { json: { name: "Studio" } };
    if (path === "/api/sessions") {
      await held;
      const res = await srv.api(method, path);
      return { json: res.json.map((s) => ({ ...s, title: `Studio ${s.title}` })) };
    }
  });
  page = await srv.open(page);
  const titles = page.locator("#list li .title");
  await expect(titles).toHaveText(["Rate limiter"]);

  await page.locator("#machine").selectOption("studio-device");
  await expect(titles).toHaveCount(0);
  await expect(page.locator("#empty")).toHaveText("Loading the sessions of Studio…");
  await expect(page.locator("#remoteBanner")).toContainText("Studio");
  release();
  await expect(titles).toHaveText(["Studio Rate limiter"]);
  // The overview offers none of this machine's insights as if they were Studio's.
  await expect(page.locator("#detail")).not.toContainText("loading");
  await expect(page.locator("#detail").getByRole("button", { name: "All insights →" })).toHaveCount(0);

  await page.locator("#remoteBanner").getByRole("button", { name: "Show this machine" }).click();
  await expect(titles).toHaveText(["Rate limiter"]);
  await expect(page.locator("#remoteBanner")).toBeHidden();
});

// Opening on another machine (a reload, a restart) says its sessions are coming, and a third machine slow to say its
// name doesn't hold them back.
test("a machine slow to answer doesn't hold back the sessions of the one shown", async ({ page }) => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  let release, sessions;
  const held = new Promise((r) => { release = r; });
  const listed = new Promise((r) => { sessions = r; });
  await machines(["studio-device", "laptop-device"], async (device, method, path) => {
    if (path === "/api/machine") {
      if (device === "laptop-device") await held;
      return { json: { name: device === "studio-device" ? "Studio" : "Laptop" } };
    }
    if (path === "/api/sessions") await listed;
  });
  await srv.init(page, () => localStorage.setItem("machine", "studio-device"));
  page = await srv.open(page);
  await expect(page.locator("#empty")).toHaveText("Loading the sessions of Studio…");
  sessions();
  await expect(page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  await expect(page.locator("#machine option[value=laptop-device]")).toHaveText("laptop-d");
  release();
  await expect(page.locator("#machine option[value=laptop-device]")).toHaveText("Laptop");
});
