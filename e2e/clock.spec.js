// Clocks out of sync between the account's machines: what is said, where, and when it goes. The machines and their
// clocks are stood in for at the core's boundary (GET /api/cloud: `clock` is how far the relay's clock is ahead of a
// machine's, in ms); test/cloud/ covers how the core gets to know them.
const { test, expect } = require("@playwright/test");
const { makeWorld, addSession, cleanup } = require("../test/helpers");
const { launch } = require("./target");

let w, srv;
test.afterEach(async () => { await srv?.stop(); srv = null; if (w) cleanup(w); w = null; });

// This machine (`me`) and Studio, each with its clock; null is one not known. `on` may change both under the page.
async function open(page, me, studio, { locale, ask } = {}) {
  w = makeWorld();
  addSession(w, { agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
  srv = await launch(w);
  const on = { me, studio, asked: 0 };
  await srv.intercept(null, ({ path, body }) => {
    if (path === "/api/cloud") return { json: { link: { state: "online" }, trust: { state: "member" }, device: "me-device", account: "acct-123456789", clockWindow: 60000,
      machines: [{ device: "me-device", me: true, online: true, clock: on.me }, { device: "studio-device", me: false, online: true, clock: on.studio }] } };
    if (path === "/api/remote") return { json: { enabled: false, log: [], reads: [], denied: [] } };
    if (path === "/api/cloud/call" && body.path === "/api/machine") { on.asked++; return ask ? ask(on) : { json: { name: "Studio" } }; }
    return null;
  });
  if (locale) await srv.init(page, () => localStorage.setItem("locale", "pt"));
  on.page = await srv.open(page);
  await expect(on.page.locator("#list li .title")).toHaveText(["Rate limiter"]);
  on.bar = on.page.locator("#clockBar");
  on.card = on.page.locator("#settings .clock");
  on.settings = () => on.page.locator("#settingsBtn").click();
  return on;
}

const SUGGESTED = " Adjusting it, in that system's date and time settings, keeps remote control working.";
const REQUIRED = " Adjust it in that system's date and time settings: remote control needs the clocks within 60 s of each other.";

for (const [what, me, studio] of [
  ["the same", 0, 0], ["30 s apart", 0, 30_000], ["both off by about the same", 70_000, 65_000], ["the other's not known", 20_000, null], ["neither known", null, null],
]) {
  test(`clocks ${what}: nothing is said`, async ({ page }) => {
    const on = await open(page, me, studio);
    await expect.poll(() => on.asked).toBeGreaterThan(0);
    await expect(on.bar).toBeHidden();
    await on.settings();
    await expect(on.page.locator("#settings")).toContainText("Studio");
    await expect(on.card).toHaveCount(0);
  });
}

// Apart, but calls still go through: said in Settings, by the machine to adjust, and nowhere else.
for (const [what, me, studio, text] of [
  ["the other's behind", 0, 35_000, "Studio: the clock is 35 s behind this machine's."],
  ["the other's ahead", 5_000, -40_000, "Studio: the clock is 45 s ahead of this machine's."],
  ["this one's behind", 35_000, 0, "This machine: the clock is 35 s behind Studio's."],
  ["this one's ahead", -50_000, 5_000, "This machine: the clock is 55 s ahead of Studio's."],
]) {
  test(`clocks apart within the window, ${what}: the adjustment is suggested in Settings`, async ({ page }) => {
    const on = await open(page, me, studio);
    await expect.poll(() => on.asked).toBeGreaterThan(0);
    await expect(on.bar).toBeHidden();
    await on.settings();
    await expect(on.card).toHaveText([text + SUGGESTED]);
    await expect(on.page.locator("#settings .warn-box.clock")).toHaveCount(0);
  });
}

// Past the window, or with one of the two timed by its own clock because it is too far from the relay's: over every
// tab, and in Settings.
for (const [what, me, studio, text] of [
  ["the other's past the window", 0, 90_000, "Studio: the clock is 90 s behind this machine's."],
  ["this one's past the window", -90_000, 0, "This machine: the clock is 90 s ahead of Studio's."],
  ["each within the window of the relay's, not of each other", 40_000, -45_000, "Studio: the clock is 85 s ahead of this machine's."],
  ["near each other, one too far from the relay's", 70_000, 30_000, "This machine: the clock is 40 s behind Studio's."],
  ["this one's off and the other's not known", 90_000, null, "This machine: the clock is 90 s behind the relay's."],
  ["minutes apart", 0, 600_000, "Studio: the clock is 10 min behind this machine's."],
  ["hours apart", 0, -3 * 3600_000, "Studio: the clock is 3 h ahead of this machine's."],
  ["days apart", 0, 5 * 86400_000, "Studio: the clock is 5 d behind this machine's."],
]) {
  test(`clocks out of the window, ${what}: the adjustment is required, over every tab`, async ({ page }) => {
    const on = await open(page, me, studio);
    await expect(on.bar).toHaveText(text + REQUIRED);
    await on.page.getByRole("button", { name: "Insights", exact: true }).click();
    await expect(on.bar).toBeVisible();
    await on.settings();
    await expect(on.page.locator("#settings .warn-box.clock")).toHaveText([text + REQUIRED]);
    await expect(on.bar).toBeHidden();
  });
}

test("a machine whose name is known is still asked, and a refusal shows its clock all the same", async ({ page }) => {
  // The core learns the clock from the answer, a refusal too: known from then on.
  const on = await open(page, 0, null, { ask: (on) => { on.studio = 90_000; return { status: 408, json: { error: "stale_call" } }; } });
  await expect(on.bar).toContainText("the clock is 90 s behind this machine's.");
  await on.page.evaluate(() => localStorage.setItem("machineNames", JSON.stringify({ "studio-device": "Studio" })));
  on.studio = null;
  const before = on.asked;
  await on.page.reload();
  await expect(on.bar).toHaveText("Studio: the clock is 90 s behind this machine's." + REQUIRED);
  expect(on.asked).toBe(before + 1);
});

test("a clock set right takes the warning away", async ({ page }) => {
  // Studio's clock is set: it connects anew, its clock unknown until it answers again.
  const on = await open(page, 0, 90_000, { ask: (on) => { on.studio ??= 200; return { json: { name: "Studio" } }; } });
  await expect(on.bar).toBeVisible();
  await on.settings();
  await expect(on.card).toHaveCount(1);
  on.studio = null;
  await expect(on.card).toHaveCount(0);
  await expect.poll(() => on.studio).toBe(200);
  await on.page.getByRole("button", { name: "← Back" }).click();
  await expect(on.bar).toBeHidden();
});

test("in Portuguese", async ({ page }) => {
  const on = await open(page, -90_000, 0, { locale: "pt" });
  await expect(on.bar).toHaveText("Esta máquina: relógio 90 s adiantado, comparado com o de Studio. "
    + "Acerte o relógio nos ajustes de data e hora do sistema: o controle remoto precisa dos relógios a no máximo 60 s um do outro.");
});
