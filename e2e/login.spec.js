// Open at login: the login item starts Hangar with --hidden, without its window; Open Hangar (the tray) shows it with
// the size and place it was saved with, and a quit before it was ever shown leaves that saved state alone.
// Desktop app only (its native window, menus and login item); Windows, where the e2e specs drive the app.
const { test, expect } = require("@playwright/test");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const { makeWorld, addSession, cleanup, waitFor } = require("../test/helpers");
const { launchApp, APP } = require("./target");

let w, app, stateFile;
test.beforeEach(() => {
  w = makeWorld();
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  stateFile = path.join(w.root, "window-state.json");
});
test.afterEach(async () => { await app?.stop(); app = null; if (w) cleanup(w); w = null; });

// A saved window, off screen like every e2e window (window-state keeps a place no monitor shows where the window is).
const saved = (width, height) => fs.writeFileSync(stateFile, JSON.stringify({
  main: { width, height, x: -32000, y: -32000, prev_x: -32000, prev_y: -32000, maximized: false, visible: true, decorated: true, fullscreen: false },
}));
const start = (args = ["--hidden"], env = {}) => launchApp(w, { HANGAR_WINDOW_STATE: stateFile, ...env }, args);

test("started from the login item, Hangar runs without its window", async () => {
  app = await start();
  expect((await app.window()).visible).toBe(false);
  expect((await app.sessions()).map((s) => s.title)).toEqual(["Rate limiter"]);
});

test("Open Hangar shows the window at the size it was saved with", async () => {
  saved(900, 700);
  app = await start();
  await app.menu("tray-open");
  await expect.poll(() => app.window()).toEqual({ visible: true, width: 900, height: 700 });
});

test("quitting before the window was ever shown leaves its saved size alone", async () => {
  saved(900, 700);
  const before = fs.readFileSync(stateFile, "utf8");
  app = await start();
  expect(await app.quits(() => app.menu("tray-quit"))).toBe(0);
  expect(fs.readFileSync(stateFile, "utf8")).toBe(before);
});

test("with nothing saved, a quit before the window showed saves nothing", async () => {
  app = await start();
  expect(await app.quits(() => app.menu("tray-quit"))).toBe(0);
  expect(fs.existsSync(stateFile)).toBe(false);
});

test("once shown, the window's size is saved on quit", async () => {
  app = await start();
  await app.menu("tray-open");
  await expect.poll(async () => (await app.window()).visible).toBe(true);
  const { width, height } = await app.window();
  expect(await app.quits(() => app.menu("tray-quit"))).toBe(0);
  expect(JSON.parse(fs.readFileSync(stateFile, "utf8")).main).toMatchObject({ width, height });
});

// How the login item brings Hangar up is Settings' to say: in the tray (above), the window minimized, or shown.
for (const [mode, shown] of [["minimized", { visible: true, minimized: true }], ["window", { visible: true, minimized: false }], ["tray", { visible: false, minimized: false }]]) {
  test(`started from the login item set to start "${mode}", the window is ${JSON.stringify(shown)}`, async () => {
    app = await start([]);
    await app.api("PATCH", "/api/app", { loginStart: mode });
    await app.stop(); app = null;
    app = await start();
    await expect.poll(() => app.shown()).toEqual(shown);
  });
}

test("started without --hidden, the window shows", async () => {
  app = await start([]);
  expect((await app.window()).visible).toBe(true);
});

// Closing and minimizing the window on Windows: closing leaves Hangar in the tray unless Settings say to quit;
// minimizing puts it in the tray when Settings say so. The tray's Open Hangar brings the window back.
test("closing the window leaves Hangar running in the tray, and Open Hangar brings it back", async () => {
  app = await start([]);
  await app.menu("window-close");
  await expect.poll(async () => (await app.window()).visible).toBe(false);
  expect((await app.sessions()).map((s) => s.title)).toEqual(["Rate limiter"]);
  await app.menu("tray-open");
  await expect.poll(async () => (await app.window()).visible).toBe(true);
});

test("with closing to the tray turned off in Settings, closing the window quits Hangar", async () => {
  app = await start([]);
  const page = await app.open();
  await page.getByRole("button", { name: "Settings" }).click();
  const box = page.getByRole("checkbox", { name: "Closing the window keeps Hangar in the tray" });
  await expect(box).toBeChecked();
  await box.uncheck();
  await expect.poll(async () => (await app.api("GET", "/api/app")).json.closeToTray).toBe(false);
  expect(await app.quits(() => app.menu("window-close"))).toBe(0);
});

test("minimizing puts the window in the tray only when Settings say so", async () => {
  app = await start([]);
  await app.menu("window-minimize");
  // Off: an ordinary minimize, the window still there (minimized, not hidden).
  await expect.poll(() => app.shown()).toEqual({ visible: true, minimized: true });
  await app.menu("tray-open");
  await expect.poll(() => app.shown()).toEqual({ visible: true, minimized: false });
  const page = await app.open();
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("checkbox", { name: "Minimizing the window puts it in the tray" }).check();
  await expect.poll(async () => (await app.api("GET", "/api/app")).json.minimizeToTray).toBe(true);
  await app.menu("window-minimize");
  await expect.poll(async () => (await app.shown()).visible).toBe(false);
  await app.menu("tray-open");
  await expect.poll(() => app.shown()).toEqual({ visible: true, minimized: false });
});

// The login item: a value named after the app in HKCU's Run key, even with the app elevated (as on CI), never in
// HKLM's (which starts it for every user); both are looked at. Turning it on or off also writes StartupApproved\Run
// (Task Manager's switch). The installed Hangar's login item has the same name, so these keys are exported before each
// spec, the app's values dropped (a spec starts with no login item), and put back from the export afterwards, types
// and all.
const NAME = "Hangar";
const WIN = "Software\\Microsoft\\Windows\\CurrentVersion\\";
const KEYS = ["HKCU", "HKLM"].flatMap((root) => [`${root}\\${WIN}Run`, `${root}\\${WIN}Explorer\\StartupApproved\\Run`]);
const RUNS = KEYS.filter((k) => k.endsWith("Version\\Run"));
function runValues() {
  return RUNS.flatMap((key) => {
    let out = "";
    try { out = execFileSync("reg", ["query", key], { encoding: "utf8" }); } catch { return []; }
    return out.split(/\r?\n/).map((l) => l.match(/^\s+(.+?)\s{4}REG_\w+\s{4}(.*)$/)).filter(Boolean).map(([, name, data]) => ({ key, name, data }));
  });
}
// Every Run value naming the test build, and the first.
const mine = () => runValues().filter((v) => v.data.toLowerCase().includes(APP.toLowerCase()));
const ours = () => mine()[0];
const setRun = ({ key, name, data }) => execFileSync("reg", ["add", key, "/v", name, "/t", "REG_SZ", "/d", data, "/f"]);
const reg = (...args) => { try { execFileSync("reg", args, { stdio: "ignore" }); return true; } catch { return false; } };
const dropApp = () => KEYS.forEach((k) => reg("delete", k, "/v", NAME, "/f"));

test.describe("the login item, the person's own", () => {
  // One Run key for all of them.
  test.describe.configure({ mode: "serial" });
  let exports;
  test.beforeEach(() => {
    exports = KEYS.map((k, i) => ({ k, file: path.join(w.root, `run${i}.reg`) })).filter(({ k, file }) => reg("export", k, file, "/y"));
    dropApp();
  });
  test.afterEach(async () => {
    await app?.stop(); app = null;
    dropApp();
    for (const { file } of exports) reg("import", file);
  });

  test("Open at Login starts Hangar with --hidden, and turned off it doesn't start it", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.menu("login");
    await waitFor(() => ours()).catch(() => {
      throw new Error(`no Run value names ${APP}: ${JSON.stringify(runValues())}\n${fs.readFileSync(path.join(w.root, "app.log"), "utf8").slice(-1000)}`);
    });
    expect(ours().data).toMatch(/--hidden/);
    // Quoted: a path with spaces, unquoted, runs a prefix of it.
    expect(ours().data.startsWith(`"${APP}"`)).toBe(true);
    expect(mine().map((v) => v.key.split("\\")[0])).toEqual(["HKCU"]);
    await app.menu("login");
    await waitFor(() => !ours());
  });

  test("a login item in HKLM's Run key moves to HKCU's", async () => {
    const hklm = RUNS.find((k) => k.startsWith("HKLM"));
    test.skip(!reg("add", hklm, "/v", NAME, "/t", "REG_SZ", "/d", `"${APP}" --hidden`, "/f"), "writing HKLM needs an administrator (CI runs as one)");
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await waitFor(() => mine().length === 1 && mine()[0].key.startsWith("HKCU"));
    expect(mine()[0].data).toMatch(/--hidden/);
  });

  // The installer's uninstall step (run on an update from its window) deletes the Run value; Hangar keeps the choice
  // and writes it again on its next start.
  test("Open at Login turned on comes back after the Run value was taken away", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.menu("login");
    await waitFor(() => ours());
    await app.stop(); app = null;
    dropApp();
    expect(ours()).toBeUndefined();
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await waitFor(() => /--hidden/.test(ours()?.data ?? ""));
    expect(mine().map((v) => v.key.split("\\")[0])).toEqual(["HKCU"]);
  });

  // Windows' Startup apps (Task Manager, Settings) turn a login item off in StartupApproved\Run, leaving the Run value:
  // the person's choice, kept, not undone by Hangar writing the item again.
  test("Open at Login turned off in Windows' Startup apps stays off, and Settings say so", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.menu("login");
    await waitFor(() => ours());
    await app.stop(); app = null;
    const approved = KEYS.find((k) => k.startsWith("HKCU") && k.endsWith("StartupApproved\\Run"));
    const OFF = "030000000000000000000000";
    execFileSync("reg", ["add", approved, "/v", NAME, "/t", "REG_BINARY", "/d", OFF, "/f"]);
    const approvedData = () => execFileSync("reg", ["query", approved, "/v", NAME], { encoding: "utf8" }).match(/REG_BINARY\s+(\w+)/)?.[1];
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    const page = await app.open();
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("checkbox", { name: "Open at login" })).not.toBeChecked();
    expect(ours()).toBeTruthy();
    expect(approvedData()).toBe(OFF);
    // Turned on again in Hangar, it is on again in Windows too.
    await page.getByRole("checkbox", { name: "Open at login" }).check();
    await waitFor(() => approvedData()?.startsWith("02"));
  });

  test("Open at Login turned off stays off on the next start", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.menu("login");
    await waitFor(() => ours());
    await app.menu("login");
    await waitFor(() => !ours());
    await app.stop(); app = null;
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.sessions();
    await new Promise((r) => setTimeout(r, 1000));
    expect(ours()).toBeUndefined();
  });

  test("a login item Hangar found from before it kept the choice counts as on", async () => {
    // Written before the app starts, so the desktop-only skip launchApp makes comes first here.
    test.skip(test.info().project.name !== "desktop", "the desktop app's own window, menus and login item");
    setRun({ key: RUNS.find((k) => k.startsWith("HKCU")), name: NAME, data: `"${APP}" --hidden` });
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.sessions();
    await app.stop(); app = null;
    dropApp();
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await waitFor(() => ours());
  });

  test("Settings' Open at login writes the login item and takes it away, like the menu's", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    const page = await app.open();
    await page.getByRole("button", { name: "Settings" }).click();
    const box = page.getByRole("checkbox", { name: "Open at login" });
    await expect(box).not.toBeChecked();
    await box.check();
    await waitFor(() => /--hidden/.test(ours()?.data ?? ""));
    await box.uncheck();
    await waitFor(() => !ours());
    // The menu's switch shows in Settings too.
    await app.menu("login");
    await waitFor(() => ours());
    await expect(box).toBeChecked();
  });

  test("hangar-cli's Open at Login writes the login item and takes it away, like the menu's", async () => {
    const instance = "login" + path.basename(w.root).replace(/[^A-Za-z0-9]/g, "");
    app = await start([], { HANGAR_E2E_LOGIN: "1", HANGAR_INSTANCE: instance });
    const set = (v) => execFileSync(path.join(path.dirname(APP), "hangar-cli.exe"), ["app", "set", "--open-at-login", v], { env: { ...process.env, HANGAR_INSTANCE: instance } });
    set("on");
    await waitFor(() => /--hidden/.test(ours()?.data ?? ""));
    set("off");
    await waitFor(() => !ours());
  });

  test("a login item from before --hidden is written again with it", async () => {
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await app.menu("login");
    const item = await waitFor(() => ours());
    await app.stop(); app = null;
    setRun({ ...item, data: `"${APP}"` });
    app = await start([], { HANGAR_E2E_LOGIN: "1" });
    await waitFor(() => /--hidden/.test(ours()?.data ?? ""));
  });
});
