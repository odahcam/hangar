// What a paired device may ask of this machine (handle_remote): nothing until remote control is on here, then only the
// session list, the actions on a session, the openers and herdr status, and restoring herdr terminals, each one logged
// with the device that asked.
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const { makeWorld, addSession, startServer, cleanup, calls } = require("./helpers");

let w, srv;
beforeEach(() => { w = makeWorld(); });
afterEach(async () => { await srv?.stop(); srv = null; cleanup(w); });

const DEVICE = "A".repeat(43);
const remote = (method, p, body) => srv.api(method, p, body, { "x-hangar-remote-device": DEVICE });

test("remote control is off until this machine turns it on", async () => {
  addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w, { HANGAR_TEST_REMOTE: "1" });
  assert.deepEqual((await remote("GET", "/api/sessions")).json, { error: "remote_off" });
  assert.equal((await srv.api("GET", "/api/remote")).json.enabled, false);
  await srv.api("PATCH", "/api/remote", { enabled: true });
  const r = await remote("GET", "/api/sessions");
  assert.equal(r.status, 200);
  assert.equal(r.json.length, 1);
});

test("a paired device reaches the sessions, never accounts, transfers, the classifier or the switch", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w, { HANGAR_TEST_REMOTE: "1" });
  await srv.api("PATCH", "/api/remote", { enabled: true });
  assert.equal((await remote("PATCH", `/api/session/${s.id}`, { note: "from afar" })).status, 200);
  assert.equal((await srv.session(s.id)).note, "from afar");
  const forbidden = [
    ["POST", "/api/accounts", { dir: w.root }],
    ["PATCH", "/api/account", { dir: w.claude, name: "x" }],
    ["DELETE", "/api/account", { dir: w.claude }],
    ["POST", `/api/transfer/${s.id}`, { to: w.claude }],
    ["POST", "/api/classify"],
    ["PATCH", "/api/classifier", { account: "own" }],
    ["PATCH", "/api/remote", { enabled: false }],
    ["GET", "/api/remote"],
    ["POST", "/api/close-idle-tabs"],
    ["GET", "/api/insights"],
    ["PATCH", "/api/openers", { app: "terminal" }],
    ["PATCH", "/api/herdr", { enabled: false }],
  ];
  for (const [m, p, b] of forbidden) assert.deepEqual((await remote(m, p, b)).json, { error: "remote_forbidden" }, `${m} ${p}`);
  assert.equal((await srv.api("GET", "/api/remote")).json.enabled, true);
  assert.deepEqual(calls(w, "claude"), []);
});

test("a paired device reads this machine's openers and herdr status and restores its herdr terminals; their settings stay out", async () => {
  srv = await startServer(w, { HANGAR_TEST_REMOTE: "1" });
  await srv.api("PATCH", "/api/remote", { enabled: true });
  const openers = await remote("GET", "/api/openers");
  assert.equal(openers.status, 200);
  assert.deepEqual(openers.json, (await srv.api("GET", "/api/openers")).json);
  const herdr = await remote("GET", "/api/herdr");
  assert.equal(herdr.status, 200);
  assert.deepEqual(Object.keys(herdr.json), ["enabled", "available", "restorable", "restoring"], "no local paths for the paired device");
  assert.equal(herdr.json.enabled, true);
  for (const p of ["/api/herdr/x", "/api/herdr/"]) {
    const r = await remote("GET", p);
    if (r.status < 400) assert.deepEqual(Object.keys(r.json), ["enabled", "available", "restorable", "restoring"], p);
  }
  // Without hc here the restore is refused by the herdr code, not by remote control.
  assert.deepEqual((await remote("POST", "/api/restore-herdr")).json, { error: "no_hc" });
  for (const [m, p, b] of [["PATCH", "/api/openers", { app: "x" }], ["PATCH", "/api/herdr", { auto: false }], ["PATCH", "/api/account", { dir: w.claude, sessionStartHook: true }]]) {
    assert.deepEqual((await remote(m, p, b)).json, { error: "remote_forbidden" }, `${m} ${p}`);
  }
});

test("a paired device lists where Resume can open a session in this machine's herdr, and opens its window", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w, { HANGAR_TEST_REMOTE: "1" });
  await srv.api("PATCH", "/api/remote", { enabled: true });
  const r = await remote("GET", `/api/herdr-places/${s.id}`);
  assert.equal(r.status, 200);
  assert.deepEqual(r.json, (await srv.api("GET", `/api/herdr-places/${s.id}`)).json);
  // Without herdr-app here, opening its window is refused by the herdr code, not by remote control.
  assert.deepEqual((await remote("POST", "/api/herdr-window")).json, { error: "no_herdr_app" });
});

test("accepted remote changes are logged with their device; reads and refusals are counted", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w, { HANGAR_TEST_REMOTE: "1" });
  await remote("GET", "/api/sessions");
  await srv.api("PATCH", "/api/remote", { enabled: true });
  await remote("PATCH", `/api/session/${s.id}`, { status: "doing" });
  for (let i = 0; i < 3; i++) await remote("GET", "/api/sessions");
  for (let i = 0; i < 600; i++) await remote("POST", "/api/classify");
  await remote("POST", "/api/" + "x".repeat(500));
  const { log, reads, denied } = (await srv.api("GET", "/api/remote")).json;
  assert.deepEqual(log.map((e) => [e.device, e.method, e.path, e.status]), [[DEVICE, "PATCH", `/api/session/${s.id}`, 200]]);
  assert.deepEqual(reads.map((r) => [r.device, r.count]), [[DEVICE, 3]]);
  const byPath = Object.fromEntries(denied.map((d) => [d.path.slice(0, 13), [d.method, d.status, d.count, d.path.length]]));
  assert.deepEqual(byPath["/api/classify"], ["POST", 403, 600, 13]);
  assert.deepEqual(byPath["/api/sessions"], ["GET", 403, 1, 13]);
  assert.deepEqual(byPath["/api/xxxxxxxx"], ["POST", 403, 1, 120]);
});

test("the remote header means nothing without the test switch", async () => {
  srv = await startServer(w);
  assert.equal((await remote("GET", "/api/remote")).status, 200);
  assert.deepEqual((await srv.api("GET", "/api/remote")).json.log, []);
});
