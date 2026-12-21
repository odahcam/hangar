// The session hooks, per account: installed in and removed from the account's settings.json beside the person's own
// settings and hooks; the helper they run telling claude's terminal how to bring the session back, and noting the
// session on the hc terminal claude runs in.
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const { spawnSync } = require("node:child_process");
const { BIN, RESUME, WIN32, makeWorld, addAccount, calls, startServer, cleanup, waitFor } = require("./helpers");

let w, srv, hcFile;
beforeEach(() => { w = makeWorld(); hcFile = path.join(w.root, "hc.json"); fs.writeFileSync(hcFile, "[]"); });
afterEach(async () => { await srv?.stop(); srv = null; cleanup(w); });

const HC = path.join(BIN, "hc.js");
const settingsFile = () => path.join(w.claude, "settings.json");
const settings = () => JSON.parse(fs.readFileSync(settingsFile(), "utf8"));
const hookOn = async () => (await srv.api("GET", "/api/accounts")).json.find((a) => a.dir === w.claude).sessionStartHook;
// The hooks follow the herdr integration (docs/decisions.md): on, every account that isn't hidden has them; off, none.
const setHerdr = (enabled) => srv.api("PATCH", "/api/herdr", { enabled });
const ours = () => (settings().hooks?.SessionStart ?? []).flatMap((g) => g.hooks).filter((h) => h.command.includes("--session-start"));
const ends = () => (settings().hooks?.SessionEnd ?? []).flatMap((g) => g.hooks).filter((h) => h.command.includes("--session-end"));
const hooked = () => { try { return ours().length === 1 && ends().length === 1; } catch { return false; } };
const start = () => startServer(w, { HANGAR_HC: HC, FAKE_HC: hcFile });
const terms = () => JSON.parse(fs.readFileSync(hcFile, "utf8"));

const mine = { hooks: [{ type: "command", command: "my-start-hook" }] };

test("with herdr on, the account gets the hooks beside its own settings and hooks; off takes them out alone", async () => {
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus", hooks: { SessionStart: [mine], Stop: [mine] } }));
  srv = await start();
  await waitFor(hooked);
  assert.equal(await hookOn(), true);
  const s = settings();
  assert.equal(s.model, "opus");
  assert.deepEqual(s.hooks.Stop, [mine]);
  assert.deepEqual(s.hooks.SessionStart[0], mine);
  assert.equal(ours()[0].type, "command");
  assert.ok(ours()[0].command.includes(path.basename(RESUME)), ours()[0].command);
  assert.ok(ends()[0].command.includes(path.basename(RESUME)) && !ends()[0].command.includes("--session-start"), ends()[0].command);
  assert.deepEqual((await setHerdr(false)).json, { ok: true });
  assert.equal(await hookOn(), false);
  assert.deepEqual(settings(), { model: "opus", hooks: { SessionStart: [mine], Stop: [mine] } });
  // Back on, once, however many times.
  await setHerdr(true);
  await setHerdr(true);
  assert.ok(hooked());
});

test("an account added later gets the hooks at once", async () => {
  srv = await start();
  const extra = addAccount(w, "extra", { scanned: false });
  assert.deepEqual((await srv.api("POST", "/api/accounts", { dir: extra })).json, { dir: extra });
  const hooks = JSON.parse(fs.readFileSync(path.join(extra, "settings.json"), "utf8")).hooks;
  assert.ok(hooks.SessionStart[0].hooks[0].command.includes("--session-start") && hooks.SessionEnd[0].hooks[0].command.includes("--session-end"));
  // Taken off Hangar, it's left without them.
  assert.deepEqual((await srv.api("DELETE", "/api/account", { dir: extra })).json, { removed: true });
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(extra, "settings.json"), "utf8")), {});
});

test("a hidden account has no hooks: hiding takes them out, herdr's switch and a new opening leave it alone, showing puts them back", async () => {
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus" }));
  const hide = (hidden) => srv.api("PATCH", "/api/account", { dir: w.claude, hidden });
  srv = await start();
  await waitFor(hooked);
  assert.deepEqual((await hide(true)).json, { ok: true });
  assert.deepEqual(settings(), { model: "opus" });
  await setHerdr(false);
  await setHerdr(true);
  assert.deepEqual(settings(), { model: "opus" });
  await srv.stop(); srv = null;
  srv = await start();
  await new Promise((r) => setTimeout(r, 1500));
  assert.deepEqual(settings(), { model: "opus" });
  assert.deepEqual((await hide(false)).json, { ok: true });
  assert.ok(hooked());
  // "Hide" in Settings goes through DELETE for an account Hangar found on its own.
  assert.deepEqual((await srv.api("DELETE", "/api/account", { dir: w.claude })).json, { hidden: true });
  assert.deepEqual(settings(), { model: "opus" });
});

// Hangar looks at the hooks when it opens and when a setting changes, not on each 15 s pass.
test("hooks taken out by hand stay out while Hangar is open, and come back when it opens again", async () => {
  srv = await start();
  await waitFor(hooked);
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus" }));
  await new Promise((r) => setTimeout(r, 17000));
  assert.deepEqual(settings(), { model: "opus" });
  await srv.stop(); srv = null;
  srv = await start();
  await waitFor(hooked);
});

// No herdr on the machine, or not up yet at login: nothing is written until hc answers.
test("with no hc answering no hooks are written, whatever the switch; they go in once it answers", async () => {
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus" }));
  fs.writeFileSync(hcFile, "not json"); // the fake hc fails on it
  srv = await start();
  assert.deepEqual((await setHerdr(true)).json, { ok: true });
  await new Promise((r) => setTimeout(r, 1500));
  assert.deepEqual(settings(), { model: "opus" });
  fs.writeFileSync(hcFile, "[]");
  await waitFor(hooked, { timeout: 25000 });
  // Gone again, off still takes them out.
  fs.writeFileSync(hcFile, "not json");
  await setHerdr(false);
  assert.deepEqual(settings(), { model: "opus" });
});

// The SessionStart hook tells the terminal how to bring the session back (OSC 7577); SessionEnd clears it when the
// person quits. Claude Code runs hooks without a controlling terminal: the sequence goes to claude's own. Here `script`
// gives a stand-in claude a terminal and records what reaches it.
const DARWIN = process.platform === "darwin";
const crypt = (s) => crypto.createHash("sha256").update(s).digest("hex");
const b64 = (s) => Buffer.from(s).toString("base64");
function underTerminal(event, input, token = "t".repeat(32)) {
  const rec = path.join(w.root, `tty-${event}.txt`);
  // The stand-in notes itself as Claude Code does, then runs the hook as a child with no terminal of its own.
  const code = `const fs = require("fs"), cp = require("child_process");
    fs.writeFileSync(${JSON.stringify(path.join(w.claude, "sessions"))} + "/" + process.pid + ".json", JSON.stringify({ pid: process.pid, sessionId: ${JSON.stringify(input.session_id)} }));
    const r = cp.spawnSync(${JSON.stringify(RESUME)}, [${JSON.stringify(event)}], { input: ${JSON.stringify(JSON.stringify(input))}, detached: true, stdio: ["pipe", "pipe", "pipe"] });
    console.log("PID=" + process.pid + " OUT=" + JSON.stringify(String(r.stdout)));`;
  // script wants a stdin it can query, or none at all.
  spawnSync("script", ["-q", rec, process.execPath, "-e", code], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, OSC7577_TOKEN: token, CLAUDE_CONFIG_DIR: w.claude } });
  const out = fs.readFileSync(rec, "latin1");
  return { out, pid: out.match(/PID=(\d+)/)?.[1], token };
}

test("SessionStart tells claude's terminal how to bring the session back, signed with its token", { skip: !DARWIN && "script's options are macOS's" }, () => {
  const id = crypto.randomUUID();
  const { out, pid, token } = underTerminal("--session-start", { session_id: id, cwd: "/w/it's here" });
  assert.match(out, /OUT=""/, "nothing on the hook's own output");
  const seq = out.match(/\x1b\]7577;([^\x1b]*):mac=([0-9a-f]{64})\x1b\\/);
  assert.ok(seq, out);
  const [, body, mac] = seq;
  assert.equal(mac, crypt(`${body}:${token}`));
  const pairs = Object.fromEntries(body.split(":").map((p) => p.split(/=(.*)/s).slice(0, 2)));
  assert.equal(pairs.pid, pid, "for the claude it runs under");
  assert.equal(pairs.argv, [RESUME, id, "--config", w.claude].map(b64).join(","));
  assert.equal(pairs.cwd, b64("/w/it's here"));
});

test("SessionEnd clears it when the person quits, and leaves it for any other end", { skip: !DARWIN && "script's options are macOS's" }, () => {
  const id = crypto.randomUUID();
  const quit = underTerminal("--session-end", { session_id: id, reason: "prompt_input_exit" });
  const seq = quit.out.match(/\x1b\]7577;([^\x1b]*):mac=([0-9a-f]{64})\x1b\\/);
  assert.ok(seq, quit.out);
  assert.match(seq[1], new RegExp(`^pid=${quit.pid}:time=\\d+:clear=1$`));
  assert.equal(seq[2], crypt(`${seq[1]}:${quit.token}`));
  for (const reason of ["other", "clear"]) {
    assert.doesNotMatch(underTerminal("--session-end", { session_id: id, reason }).out, /\x1b\]7577;/, reason);
  }
});

test("without the terminal's token nothing is sent", { skip: !DARWIN && "script's options are macOS's" }, () => {
  assert.doesNotMatch(underTerminal("--session-start", { session_id: crypto.randomUUID(), cwd: "/w" }, "").out, /\x1b\]7577;/);
});

// An earlier Hangar installed SessionStart alone: the hooks are written again as this one writes them, SessionEnd too.
test("hooks installed before SessionEnd existed get it when Hangar starts", async () => {
  const old = { hooks: [{ type: "command", command: "'/Old/Hangar.app/Contents/MacOS/hangar-resume' --session-start" }] };
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus", hooks: { SessionStart: [mine, old] } }));
  srv = await start();
  const end = () => (settings().hooks?.SessionEnd ?? []).flatMap((g) => g.hooks).some((h) => h.command.includes("--session-end"));
  await waitFor(end);
  assert.equal(ours().length, 1);
  assert.ok(ours()[0].command.includes(path.basename(RESUME)) && !ours()[0].command.includes("/Old/"), ours()[0].command);
  assert.deepEqual(settings().hooks.SessionStart[0], mine);
  assert.equal(settings().model, "opus");
});

// Claude Code writes the same settings.json: hooks that are already this install's aren't written again.
test("hooks already current are left as they are when Hangar starts", async () => {
  srv = await start();
  await waitFor(hooked);
  await srv.stop(); srv = null;
  const before = fs.statSync(settingsFile()).mtimeMs;
  const text = fs.readFileSync(settingsFile(), "utf8");
  await new Promise((r) => setTimeout(r, 50));
  srv = await start();
  await new Promise((r) => setTimeout(r, 1500));
  assert.equal(fs.readFileSync(settingsFile(), "utf8"), text);
  assert.equal(fs.statSync(settingsFile()).mtimeMs, before, "not written again");
});

test("with herdr off, Hangar starting adds no hooks", async () => {
  fs.writeFileSync(settingsFile(), JSON.stringify({ model: "opus" }));
  srv = await start();
  await setHerdr(false);
  assert.deepEqual(settings(), { model: "opus" });
  await srv.stop(); srv = null;
  srv = await start();
  await new Promise((r) => setTimeout(r, 1500));
  assert.deepEqual(settings(), { model: "opus" });
  assert.equal(await hookOn(), false);
});

test("taking the hooks out of a settings.json that only had them leaves no empty hooks behind", async () => {
  srv = await start();
  await waitFor(hooked);
  await setHerdr(false);
  assert.deepEqual(settings(), {});
});

test("a hook of Hangar's from another install is replaced, not added to", async () => {
  const old = { hooks: [{ type: "command", command: "'/Old/Hangar.app/Contents/MacOS/hangar-resume' --session-start" }] };
  fs.writeFileSync(settingsFile(), JSON.stringify({ hooks: { SessionStart: [old] } }));
  srv = await start();
  await waitFor(() => hooked() && !ours()[0].command.includes("/Old/"));
});

test("settings.json keeps its mode, a new one is the owner's alone, and a symlinked one stays a link", { skip: WIN32 }, async () => {
  srv = await start();
  await waitFor(hooked);
  assert.equal(fs.statSync(settingsFile()).mode & 0o777, 0o600);
  fs.chmodSync(settingsFile(), 0o640);
  await setHerdr(false);
  assert.equal(fs.statSync(settingsFile()).mode & 0o777, 0o640);
  // Kept in a dotfiles folder, linked from the account.
  const real = path.join(w.root, "dotfiles-settings.json");
  fs.writeFileSync(real, JSON.stringify({ model: "opus" }));
  fs.chmodSync(real, 0o600);
  fs.rmSync(settingsFile());
  fs.symlinkSync(real, settingsFile());
  await setHerdr(true);
  assert.ok(fs.lstatSync(settingsFile()).isSymbolicLink());
  assert.equal(JSON.parse(fs.readFileSync(real, "utf8")).model, "opus");
  assert.equal(ours().length, 1);
  assert.equal(fs.statSync(real).mode & 0o777, 0o600);
});

test("an unreadable settings.json is left alone, and said", async () => {
  fs.writeFileSync(settingsFile(), "{ not json");
  srv = await start();
  const r = await setHerdr(true);
  assert.deepEqual([r.status, r.json.error], [409, "settings_unreadable"]);
  assert.equal(fs.readFileSync(settingsFile(), "utf8"), "{ not json");
  // The per-account switch is gone: the hooks follow herdr.
  assert.ok((await srv.api("PATCH", "/api/account", { dir: w.claude, sessionStartHook: true })).status >= 400);
  assert.equal(fs.readFileSync(settingsFile(), "utf8"), "{ not json");
});

test("the hook calls the hc set in Settings, and follows it when it changes", async () => {
  srv = await start();
  await waitFor(hooked);
  assert.ok(!ours()[0].command.includes("--hc"));
  await srv.api("PATCH", "/api/herdr", { hcPath: "/opt/hc" });
  assert.match(ours()[0].command, /--hc ['"]\/opt\/hc['"]$/);
  await srv.api("PATCH", "/api/herdr", { hcPath: "" });
  assert.ok(!ours()[0].command.includes("--hc"));
});

// --- the helper the hook runs
const id = crypto.randomUUID();
const runHook = (env, input = JSON.stringify({ session_id: id, source: "startup" })) =>
  spawnSync(RESUME, ["--session-start"], { input, encoding: "utf8", env: { ...process.env, HANGAR_HC: HC, FAKE_HC: hcFile, FAKE_LOG: w.log, ...env } });

test("the helper notes the session and the terminal's pid on the hc terminal claude runs in, printing nothing", () => {
  fs.writeFileSync(hcFile, JSON.stringify([{ address: "t1", pid: 4242, fg: 5000, labels: { other: "x" } }]));
  const r = runHook({ HC_TERMINAL_ID: "t1" });
  assert.deepEqual([r.status, r.stdout, r.stderr], [0, "", ""]);
  assert.deepEqual(terms()[0].labels, { other: "x", "hangar.session": id, "hangar.pid": "4242" });
});

test("outside an hc terminal, with a session id that isn't one, or a terminal hc doesn't know, the helper does nothing", () => {
  fs.writeFileSync(hcFile, JSON.stringify([{ address: "t1", pid: 4242, fg: 5000, labels: {} }]));
  const env = { ...process.env };
  delete env.HC_TERMINAL_ID;
  const outside = spawnSync(RESUME, ["--session-start"], { input: JSON.stringify({ session_id: id }), encoding: "utf8", env: { ...env, HANGAR_HC: HC, FAKE_HC: hcFile, FAKE_LOG: w.log } });
  assert.deepEqual([outside.status, outside.stdout], [0, ""]);
  assert.equal(calls(w, "hc").length, 0);
  for (const r of [runHook({ HC_TERMINAL_ID: "t1" }, JSON.stringify({ session_id: "../x" })), runHook({ HC_TERMINAL_ID: "t1" }, "not json"), runHook({ HC_TERMINAL_ID: "t9" })]) {
    assert.deepEqual([r.status, r.stdout], [0, ""]);
  }
  assert.deepEqual(terms()[0].labels, {});
});

test("the helper calls the hc given with --hc", () => {
  fs.writeFileSync(hcFile, JSON.stringify([{ address: "t1", pid: 4242, fg: 5000, labels: {} }]));
  const env = { ...process.env, HC_TERMINAL_ID: "t1", FAKE_HC: hcFile, FAKE_LOG: w.log };
  delete env.HANGAR_HC;
  const r = spawnSync(RESUME, ["--session-start", "--hc", HC], { input: JSON.stringify({ session_id: id }), encoding: "utf8", env });
  assert.equal(r.status, 0);
  assert.equal(terms()[0].labels["hangar.session"], id);
});

// The command as installed, run the way Claude Code runs hooks: in a POSIX shell (Git Bash on Windows).
const SH = WIN32 ? path.join(process.env.ProgramFiles || "C:\\Program Files", "Git", "bin", "bash.exe") : "/bin/sh";
test("the installed command runs in a shell and notes the session", { skip: !fs.existsSync(SH) }, async () => {
  fs.writeFileSync(hcFile, JSON.stringify([{ address: "t1", pid: 4242, fg: 5000, labels: {} }]));
  srv = await start();
  await srv.api("PATCH", "/api/herdr", { hcPath: HC });
  const env = { ...process.env, HC_TERMINAL_ID: "t1", FAKE_HC: hcFile, FAKE_LOG: w.log };
  delete env.HANGAR_HC;
  const r = spawnSync(SH, ["-c", ours()[0].command], { input: JSON.stringify({ session_id: id }), encoding: "utf8", env });
  assert.deepEqual([r.status, r.stdout, r.stderr], [0, "", ""]);
  assert.equal(terms()[0].labels["hangar.session"], id);
});
