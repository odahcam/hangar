// herdr-core terminals (through a fake hc): which session runs in which terminal, and the sessions a restart lost
// typed back into their recovered terminal's shell.
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { BIN, RESUME, makeWorld, addSession, addLive, calls, startServer, cleanup, waitFor } = require("./helpers");

let w, srv, hcFile;
beforeEach(() => { w = makeWorld(); hcFile = path.join(w.root, "hc.json"); });
afterEach(async () => { await srv?.stop(); srv = null; cleanup(w); });

const SESSION = "hangar.session", PID = "hangar.pid";
const setTerms = (terms) => fs.writeFileSync(hcFile, JSON.stringify(terms));
const terms = () => JSON.parse(fs.readFileSync(hcFile, "utf8"));
// The server types into hc's terminals from a thread of its own only when HANGAR_HC names one.
const start = (env = {}) => startServer(w, { HANGAR_HC: path.join(BIN, "hc.js"), FAKE_HC: hcFile, HC_TERMINAL_ID: "t99", ...env });
// Started as the login item starts it, right after the computer starts (the app's --hidden).
const startAtLogin = (env = {}) => start({ HANGAR_TEST_LOGIN: "1", ...env });
const sends = () => calls(w, "hc").filter((c) => c.args[0] === "send");
// The world's account isn't the default one: the line names it.
const lineFor = (s) => `cd '${s.cwd}' && '${RESUME}' '${s.id}' '--config' '${w.claude}'`;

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
  assert.equal(sends().length, 0);
});

test("started at login, a recovered terminal gets its session's resume line typed into its shell, once", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await startAtLogin();
  assert.equal((await srv.api("GET", "/api/herdr")).json.auto, false, "restored with Settings' restoring on its own off");
  await waitFor(() => sends().length);
  assert.deepEqual(sends()[0].args, ["send", "t1", lineFor(s)]);
  // The note now carries the new pid: a resume that didn't take leaves a shell that isn't typed into again.
  assert.equal(terms()[0].labels[PID], "4242");
});

test("a recovered terminal running something else, or another machine's, is left alone", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([
    { address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } },
    { address: "mac/t2", pid: 4343, fg: 4343, labels: { [SESSION]: s.id, [PID]: "1" } },
  ]);
  srv = await start();
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.available, st.restorable], [true, []]);
  assert.equal(sends().length, 0);
});

test("Resume and the global restore type into the recovered terminal instead of opening a tab", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  // Restoring waits to be asked for: the calls below find it recovered.
  setTerms([{ address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  await srv.api("PATCH", "/api/herdr", { auto: false });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("GET", "/api/herdr")).json.restorable, [{ terminal: "t1", session: s.id }]);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { restored: "t1" });
  assert.deepEqual(sends().map((c) => c.args[2]), [lineFor(s)]);
  assert.ok(!calls(w).some((c) => c.bin === "osascript" || c.bin === "wt"), "no terminal tab opened");

  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const r = await srv.api("POST", "/api/restore-herdr");
  assert.deepEqual(r.json, { restored: [{ terminal: "t1", session: s.id }], failed: [] });
  assert.equal(sends().length, 2);
});

// Opened by hand, someone may be typing into a shell: `hc send` would hold the line for their draft and then submit it
// to whatever runs there by then. Restoring on its own waits for Settings to turn it on.
test("opened by hand, a recovered terminal is left to the button unless Settings turn restoring on its own on", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  const gets = () => calls(w, "hc").filter((c) => c.args[0] === "get").length;
  const before = gets();
  await waitFor(() => gets() > before, { timeout: 20000 });
  assert.equal(sends().length, 0);
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.auto, st.restorable, st.restoring], [false, [{ terminal: "t1", session: s.id }], false]);
  await srv.api("PATCH", "/api/herdr", { auto: true });
  assert.equal((await srv.api("GET", "/api/herdr")).json.auto, true);
  await waitFor(() => sends().length, { timeout: 20000 });
  assert.deepEqual(sends().map((c) => c.args[2]), [lineFor(s)]);
});

test("started at login, restoring on its own ends after a while", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await startAtLogin({ HANGAR_LOGIN_RESTORE_MS: "1" });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const gets = () => calls(w, "hc").filter((c) => c.args[0] === "get").length;
  const before = gets();
  await waitFor(() => gets() > before, { timeout: 20000 });
  assert.equal(sends().length, 0);
  assert.equal((await srv.api("GET", "/api/herdr")).json.restoring, false);
});

// Restoring on its own is the same feature as the button (docs/decisions.md): with it on, what's recovered is said to be
// on its way, not offered.
test("with restoring on its own, the recovered terminals are said to be restoring, and none once restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  // The shell isn't at its prompt yet: the background pass leaves it, as after a restart before the shell is up.
  setTerms([{ address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await startAtLogin();
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const st = (await srv.api("GET", "/api/herdr")).json;
  if (st.restorable.length) assert.equal(st.restoring, true);
  await waitFor(() => sends().length, { timeout: 20000 });
  const after = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([after.restorable, after.restoring], [[], false]);
});

test("a session that started after the last scan is restored too", async () => {
  setTerms([]);
  srv = await start();
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  // The background pass may get to it first; either way it is typed once.
  const r = await srv.api("POST", "/api/restore-herdr");
  assert.deepEqual(r.json.failed, []);
  await waitFor(() => sends().length);
  assert.deepEqual(sends().map((c) => c.args[2]), [lineFor(s)]);
});

test("the background pass and the global button racing type the line once", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  await Promise.all([1, 2, 3].map(() => srv.api("POST", "/api/restore-herdr")));
  await waitFor(() => sends().length);
  assert.equal(sends().length, 1);
});

test("a program opened in the shell while the line is made ready doesn't get it", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  // The background pass would otherwise get to the terminal first and take the failure for itself.
  await srv.api("PATCH", "/api/herdr", { auto: false });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, busyOnLabel: 6000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const r = await srv.api("POST", "/api/restore-herdr");
  assert.deepEqual(r.json.failed, [{ terminal: "t1", session: s.id, error: "the shell is no longer at its prompt" }]);
  assert.equal(sends().length, 0);
});

// hc send holds the line while someone types a draft, then submits it to whatever runs by then: no way to stop that
// from Hangar, but it is said, not reported as restored.
test("a line that went to another program, opened while hc held it, is reported as not restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await start();
  setTerms([{ address: "t1", pid: 4242, fg: 4242, sendLandsIn: { pid: 6000, argv: ["ssh", "box"] }, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const r = await srv.api("POST", "/api/restore-herdr");
  assert.deepEqual(r.json, { restored: [], failed: [{ terminal: "t1", session: s.id, error: "the line went to ssh, not the shell" }] });
  assert.equal(sends().length, 1);
});

// Another claude (or a node REPL) the person had opened takes the line as its input: by name alone it would pass for
// the session coming back. Only a program carrying the session's id counts.
test("a line that went to another claude is reported as not restored; the session's own claude counts", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await start();
  setTerms([{ address: "t1", pid: 4242, fg: 4242, sendLandsIn: { pid: 6000, argv: ["/u/.local/bin/claude"] }, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json.failed, [{ terminal: "t1", session: s.id, error: "the line went to claude, not the shell" }]);
  setTerms([{ address: "t1", pid: 4343, fg: 4343, sendLandsIn: { pid: 6001, argv: ["/u/.local/bin/claude", "--resume", s.id] }, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json, { restored: [{ terminal: "t1", session: s.id }], failed: [] });
});

// On Windows hc reports the shell in front even while a program runs in it: what runs under the shell is looked at
// (HANGAR_HC_CHILDREN does it here). A shell running ssh, python or a password prompt isn't at its prompt.
test("where hc shows the shell in front while a program runs, a shell running one isn't typed into", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  // The terminal's shell, with a program running under it.
  const shell = spawn(process.execPath, ["-e", "require('node:child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30e3)'], { stdio: 'ignore' }); setTimeout(() => {}, 600e3)"], { stdio: "ignore" });
  w.children.push(shell);
  setTerms([]);
  srv = await start({ HANGAR_HC_CHILDREN: "1" });
  setTerms([{ address: "t1", pid: shell.pid, fg: shell.pid, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  await waitFor(() => (srv.api("GET", "/api/herdr").then((r) => r.json.available)));
  assert.deepEqual((await srv.api("GET", "/api/herdr")).json.restorable, []);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json, { restored: [], failed: [] });
  assert.equal(sends().length, 0);
});

// On Windows, before claude notes itself (sessions/<pid>.json), the claude the helper starts under the shell runs
// --resume with the session's id.
test("where hc shows the shell in front, claude resuming the session under it counts as restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  const trigger = path.join(w.root, "sent.json");
  // The shell's stand-in: once the line is sent, it starts "claude --resume <id>" under itself (the id is the line's
  // second word, after the helper's path).
  const code = `const fs = require("node:fs"); const t = setInterval(() => { if (!fs.existsSync(${JSON.stringify(trigger)})) return; clearInterval(t);
    const id = JSON.parse(fs.readFileSync(${JSON.stringify(trigger)}, "utf8"))[1];
    require("node:child_process").spawn(process.execPath, ["-e", "setTimeout(() => {}, 30e3)", "--", "--resume", id], { stdio: "ignore" }); }, 100); setTimeout(() => {}, 600e3);`;
  const shell = spawn(process.execPath, ["-e", code], { stdio: "ignore" });
  w.children.push(shell);
  setTerms([]);
  srv = await start({ HANGAR_HC_CHILDREN: "1" });
  setTerms([{ address: "t1", pid: shell.pid, fg: shell.pid, sendLandsIn: { pid: shell.pid, argv: ["pwsh.exe"] }, sendTrigger: trigger, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json, { restored: [{ terminal: "t1", session: s.id }], failed: [] });
});

// A claude that can't find the session starts with --resume and quits at once: seen up for a moment, not restored.
test("a claude that resumes and quits at once is reported as not restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  const trigger = path.join(w.root, "sent.json");
  const code = `const fs = require("node:fs"); const t = setInterval(() => { if (!fs.existsSync(${JSON.stringify(trigger)})) return; clearInterval(t);
    const id = JSON.parse(fs.readFileSync(${JSON.stringify(trigger)}, "utf8"))[1];
    require("node:child_process").spawn(process.execPath, ["-e", "setTimeout(() => {}, 300)", "--", "--resume", id], { stdio: "ignore" }); }, 100); setTimeout(() => {}, 600e3);`;
  const shell = spawn(process.execPath, ["-e", code], { stdio: "ignore" });
  w.children.push(shell);
  setTerms([]);
  srv = await start({ HANGAR_HC_CHILDREN: "1" });
  setTerms([{ address: "t1", pid: shell.pid, fg: shell.pid, sendLandsIn: { pid: shell.pid, argv: ["pwsh.exe"] }, sendTrigger: trigger, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json.failed, [{ terminal: "t1", session: s.id, error: "the session didn't start in the terminal" }]);
});

// The resume helper takes the session's id too, but it can start and claude still fail (seen with a claude that
// couldn't run): only claude resuming the session counts.
test("a resume helper whose claude never starts is reported as not restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await start();
  setTerms([{ address: "t1", pid: 4242, fg: 4242, sendLandsIn: "helper", labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json.failed, [{ terminal: "t1", session: s.id, error: "the session didn't start in the terminal" }]);
});

// On Windows hc reports the shell in front even while claude runs: the session running under the terminal counts.
test("a session that runs under the terminal while hc shows the shell in front counts as restored", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await start();
  // A lone process stands for the terminal's shell, alive with nothing under it (on Windows what runs under it is looked
  // at); the session starts as a claude of that pid.
  const shell = spawn(process.execPath, ["-e", "setTimeout(() => {}, 600e3)"], { stdio: "ignore" });
  w.children.push(shell);
  setTerms([{ address: "t1", pid: shell.pid, fg: shell.pid, sendLandsIn: { pid: shell.pid, argv: ["pwsh.exe", "-NoExit"] },
    sessionsDir: path.join(w.claude, "sessions"), labels: { [SESSION]: s.id, [PID]: "1" } }]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json, { restored: [{ terminal: "t1", session: s.id }], failed: [] });
});

test("restoring only when asked: the background pass leaves a recovered terminal to the button", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([]);
  srv = await start();
  assert.deepEqual((await srv.api("PATCH", "/api/herdr", { auto: false })).json, { ok: true });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const gets = () => calls(w, "hc").filter((c) => c.args[0] === "get").length;
  const before = gets();
  await waitFor(() => gets() > before, { timeout: 20000 });
  assert.equal(sends().length, 0);
  assert.equal(terms()[0].labels[PID], "1", "the note stays for the button");
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.equal(st.auto, false);
  assert.deepEqual(st.restorable, [{ terminal: "t1", session: s.id }]);
  assert.equal(st.restoring, false, "waiting for the button, not being restored");
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json.restored, [{ terminal: "t1", session: s.id }]);
  assert.deepEqual(sends().map((c) => c.args[2]), [lineFor(s)]);
});

test("with the integration off, the notes go, nothing is typed and Resume opens a tab", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  await srv.api("PATCH", "/api/herdr", { enabled: false });
  assert.deepEqual(terms()[0].labels, {});
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.enabled, st.available, st.restorable], [false, false, []]);
  assert.equal((await srv.api("POST", "/api/restore-herdr")).status, 409);
  assert.notDeepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { restored: "t1" });
  assert.equal(sends().length, 0);
  assert.ok(calls(w).some((c) => c.bin === "osascript" || c.bin === "wt"), "a terminal tab opened");
});

test("the hc path set in Settings is the hc called", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  // No HANGAR_HC, and a test world doesn't look for the user's hc: none until the path is set.
  srv = await startServer(w, { FAKE_HC: hcFile });
  assert.equal((await srv.api("GET", "/api/herdr")).json.available, false);
  const bin = path.join(BIN, "hc.js");
  await srv.api("PATCH", "/api/herdr", { hcPath: ` ${bin} ` });
  const st = (await srv.api("GET", "/api/herdr")).json;
  assert.deepEqual([st.hcPath, st.hc, st.available, st.restorable], [bin, bin, true, [{ terminal: "t1", session: s.id }]]);
  assert.deepEqual((await srv.api("POST", "/api/restore-herdr")).json.restored, [{ terminal: "t1", session: s.id }]);
  assert.equal((await srv.api("PATCH", "/api/herdr", { enabled: "no" })).status, 400);
  // A relative path, or "~" that nothing expands, would be looked up from the session's repository by the hook.
  for (const hcPath of ["hc", "bin/hc", "~/.local/bin/hc"]) {
    assert.deepEqual((await srv.api("PATCH", "/api/herdr", { hcPath })).json, { error: "hc_path_relative" }, hcPath);
  }
  assert.equal((await srv.api("GET", "/api/herdr")).json.hcPath, bin);
  assert.deepEqual((await srv.api("PATCH", "/api/herdr", { hcPath: "" })).json, { ok: true });
});

test("a shell it can't type into is reported, not typed into", async () => {
  const s = addSession(w, { cwd: "/w/acme/api", turns: [{ user: "a" }] });
  setTerms([{ address: "t1", pid: 4242, fg: 5000, labels: { [SESSION]: s.id, [PID]: "1" } }]);
  srv = await start();
  await srv.api("PATCH", "/api/herdr", { auto: false });
  setTerms([{ address: "t1", pid: 4242, fg: 4242, fgName: "fish", labels: { [SESSION]: s.id, [PID]: "1" } }]);
  const r = await srv.api("POST", "/api/restore-herdr");
  assert.deepEqual(r.json.failed, [{ terminal: "t1", session: s.id, error: "unsupported shell fish" }]);
  assert.equal(sends().length, 0);
});
