// herdr-core terminals (through a fake hc): which session runs in which terminal. Sessions come back after a restart
// through hc itself (the account's hooks, test/hook.test.js); Hangar never types into a terminal.
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { BIN, makeWorld, addSession, addLive, calls, startServer, cleanup, waitFor } = require("./helpers");

let w, srv, hcFile;
beforeEach(() => { w = makeWorld(); hcFile = path.join(w.root, "hc.json"); });
afterEach(async () => { await srv?.stop(); srv = null; cleanup(w); });

const SESSION = "hangar.session", PID = "hangar.pid";
const setTerms = (terms) => fs.writeFileSync(hcFile, JSON.stringify(terms));
const terms = () => JSON.parse(fs.readFileSync(hcFile, "utf8"));
// The server notes hc's terminals from a thread of its own only when HANGAR_HC names one.
const start = (env = {}) => startServer(w, { HANGAR_HC: path.join(BIN, "hc.js"), FAKE_HC: hcFile, HC_TERMINAL_ID: "t99", ...env });
const typed = () => calls(w, "hc").filter((c) => c.args[0] === "send" || c.args[0] === "keys");

test("the session running in a terminal is noted on it, with the terminal's pid", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  addLive(w, s);
  // The claude runs under the terminal's program: this test's process stands for it.
  setTerms([{ address: "t1", pid: process.pid, fg: process.pid, labels: {} }]);
  srv = await start();
  await waitFor(() => terms()[0].labels[SESSION] === s.id);
  assert.equal(terms()[0].labels[PID], String(process.pid));
  assert.ok(calls(w, "hc").every((c) => !c.identity), "hc is called as the user, not as the terminal Hangar came from");
});

test("a terminal whose claude exited loses its note, and nothing is typed into it", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "4242" } }]);
  srv = await start();
  await waitFor(() => !terms()[0].labels[SESSION]);
  assert.equal(typed().length, 0);
});

// A terminal hc recovered with a shell (the session didn't tell hc how to come back): its note goes, nothing is typed
// into it, and Resume opens the session as for any closed one.
test("a terminal a restart left with a shell loses its note; nothing is typed, and Resume opens the session", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  await waitFor(() => !terms()[0].labels[SESSION]);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { opened: true });
  assert.equal(typed().length, 0);
});

test("herdr's status says whether it is on and answers, and nothing about restoring", async () => {
  setTerms([]);
  srv = await start();
  assert.deepEqual(Object.keys((await srv.api("GET", "/api/herdr")).json).sort(), ["available", "enabled", "hc", "hcPath"]);
  assert.equal((await srv.api("POST", "/api/restore-herdr")).status, 404);
});

test("with the integration off, the notes go and Resume opens a tab", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  addLive(w, s);
  setTerms([{ address: "t1", pid: process.pid, fg: process.pid, labels: {} }]);
  srv = await start();
  await waitFor(() => terms()[0].labels[SESSION] === s.id);
  await srv.api("PATCH", "/api/herdr", { enabled: false });
  assert.deepEqual(terms()[0].labels, {});
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.enabled, st.available], [false, false]);
  assert.equal(typed().length, 0);
});

test("the hc path set in Settings is the hc called", async () => {
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: {} }]);
  // No HANGAR_HC, and a test world doesn't look for the user's hc: none until the path is set.
  srv = await startServer(w, { FAKE_HC: hcFile });
  assert.equal((await srv.api("GET", "/api/herdr")).json.available, false);
  const bin = path.join(BIN, "hc.js");
  await srv.api("PATCH", "/api/herdr", { hcPath: ` ${bin} ` });
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.hcPath, st.hc, st.available], [bin, bin, true]);
  assert.equal((await srv.api("PATCH", "/api/herdr", { enabled: "no" })).status, 400);
  // A relative path, or "~" that nothing expands, would be looked up from the session's repository by the hook.
  for (const hcPath of ["hc", "bin/hc", "~/.local/bin/hc"]) {
    assert.deepEqual((await srv.api("PATCH", "/api/herdr", { hcPath })).json, { error: "hc_path_relative" }, hcPath);
  }
  assert.equal((await srv.api("GET", "/api/herdr")).json.hcPath, bin);
  assert.deepEqual((await srv.api("PATCH", "/api/herdr", { hcPath: "" })).json, { ok: true });
});
