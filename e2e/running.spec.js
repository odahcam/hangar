// "Go to terminal" for a session already running in a herdr terminal (docs/decisions.md): its pane focused or, without
// one, the terminal shown over the tab; never a second copy. And with Terminal closed, nothing but opening a session in
// it starts it. The core is the real one; hc, herdr-app and osascript are stood in for (test/bin).
const { test, expect } = require("@playwright/test");
const fs = require("node:fs");
const path = require("node:path");
const { BIN, DARWIN, makeWorld, addSession, addLive, setTabs, closeTerminal, calls, cleanup } = require("../test/helpers");
const { launch } = require("./target");

test.skip(!DARWIN, "only macOS brings a running session's terminal forward here, and has Terminal.app");

let w, srv, s;
test.beforeEach(() => { w = makeWorld(); });
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

const closedFile = () => path.join(w.root, "herdr-closed");
// "Rate limiter" running in herdr terminal t4, with herdr's window showing `panes`. The claude stand-in is this
// process's child: this process stands for the terminal's program.
async function running(page, panes, env = {}) {
  s = addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  addLive(w, s);
  setTabs(w, []);
  const hc = path.join(w.root, "hc.json"), spaces = path.join(w.root, "spaces.json");
  fs.writeFileSync(hc, JSON.stringify([{ address: "t4", pid: process.pid, fg: 5000, labels: { "hangar.session": s.id, "hangar.pid": String(process.pid) } }]));
  fs.writeFileSync(spaces, JSON.stringify({ spaces: [{ id: "spA", name: "api", machine: null, active: true,
    tabs: [{ id: "tbA1", name: "1", active: true, terminals: panes.map((terminal) => ({ terminal })) }] }] }));
  srv = await launch(w, { HANGAR_HC: path.join(BIN, "hc.js"), FAKE_HC: hc, HANGAR_HERDR_APP: path.join(BIN, "herdr-app.js"),
    FAKE_HERDR_SPACES: spaces, FAKE_HERDR_CLOSED: closedFile(), ...env });
  page = await srv.open(page);
  await page.locator("#list li", { hasText: "Rate limiter" }).locator(".title").click();
  return page;
}
const button = (page) => page.locator("#detail").getByRole("button", { name: "Go to terminal" });
const shown = () => calls(w, "herdr-app").filter((c) => c.args[0] === "do").map((c) => c.args.slice(1));
const noSecondCopy = () => {
  expect(calls(w, "osascript").filter((c) => c.script.includes("do script"))).toEqual([]);
  expect(calls(w, "hc").filter((c) => c.args[0] === "run" || c.args[0] === "send")).toEqual([]);
};

test("without a pane, the terminal is shown over herdr's tab, without asking where nor an error, every time", async ({ page }) => {
  page = await running(page, ["t7"]);
  for (const n of [1, 2]) {
    await button(page).click();
    await expect.poll(shown).toEqual(Array(n).fill(["terminal.peek", "--terminal", "t4"]));
    await expect(button(page)).toBeEnabled();
  }
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator("#toast")).toBeHidden();
  noSecondCopy();
});

test("with a pane, it is focused", async ({ page }) => {
  page = await running(page, ["t7", "t4"]);
  await button(page).click();
  await expect.poll(shown).toEqual([["agent.focus", "--terminal", "t4"]]);
  await expect(button(page)).toBeEnabled();
  await expect(page.locator("#toast")).toBeHidden();
  noSecondCopy();
});

test("herdr refusing to show it is said, and the button comes back", async ({ page }) => {
  page = await running(page, [], { FAKE_HERDR_REFUSES: "terminal.peek" });
  await button(page).click();
  await expect(page.locator("#toast")).toContainText('no running terminal "t4"');
  await expect(button(page)).toBeEnabled();
  noSecondCopy();
});

test("herdr's window closed is said, and the button comes back", async ({ page }) => {
  page = await running(page, ["t4"]);
  fs.writeFileSync(closedFile(), "");
  await button(page).click();
  await expect(page.locator("#toast")).toContainText("no Herdr window");
  await expect(button(page)).toBeEnabled();
  noSecondCopy();
});

test("a closed Terminal stays closed through the list, going to a herdr session and Insights", async ({ page }) => {
  closeTerminal(w);
  page = await running(page, []);
  await button(page).click();
  await expect.poll(shown).toEqual([["terminal.peek", "--terminal", "t4"]]);
  await page.locator("#tabs").getByRole("button", { name: "Insights" }).click();
  await expect(page.locator("#insights .panel h2", { hasText: "Idle Terminal tabs" })).toBeVisible();
  await expect(page.getByRole("button", { name: /idle tabs/ })).toHaveCount(0);
  expect(calls(w, "osascript").length).toBeGreaterThan(0);
  expect(calls(w, "launch")).toEqual([]);
});

test("a closed Terminal is started by resuming a session in it", async ({ page }) => {
  closeTerminal(w);
  addSession(w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  page = await srv.open(page);
  await page.locator("#list li", { hasText: "Rate limiter" }).locator(".title").click();
  expect(calls(w, "launch")).toEqual([]);
  await page.locator("#detail").getByRole("button", { name: "Resume", exact: true }).click();
  await expect.poll(() => calls(w, "launch").length).toBe(1);
});
