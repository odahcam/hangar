// Live sessions, transcript backup and the terminal actions (through a fake osascript on macOS, a fake wt.exe on Windows).
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { RESUME, DARWIN, WIN32, makeWorld, addAccount, addSession, appendTurns, addLive, setTabs, closeTerminal, calls, resumed, startServer, cleanup, waitFor } = require("./helpers");

let w, srv;
beforeEach(() => { w = makeWorld(); });
afterEach(async () => { await srv?.stop(); srv = null; cleanup(w); });

const backupOf = (s) => path.join(w.data, "transcripts", s.id + ".jsonl");
const tick = (ms = 50) => new Promise((r) => setTimeout(r, ms));
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };

test("a session with a running process is live, with its pid and tty", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const child = addLive(w, s);
  srv = await startServer(w);
  const row = await srv.session(s.id);
  assert.equal(row.live.pid, child.pid);
  assert.ok(row.live.tty, "tty is reported");
});

test("a registered session whose process is gone is not live", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  fs.writeFileSync(path.join(w.claude, "sessions", "999999.json"), JSON.stringify({ pid: 999999, sessionId: s.id, cwd: s.cwd }));
  srv = await startServer(w);
  assert.equal((await srv.session(s.id)).live, null);
});

test("a live session without a name takes the Terminal tab title", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "first prompt" }] });
  addLive(w, s);
  srv = await startServer(w);
  const { tty } = (await srv.session(s.id)).live;
  setTabs(w, [{ tty, busy: true, title: "✳ Tab title" }]);
  assert.equal((await srv.session(s.id)).title, "Tab title");
});

test("resuming a closed session opens a new Terminal tab running the resume helper in its cwd", { skip: !DARWIN }, async () => {
  const s = addSession(w, { cwd: "/work/it's here", turns: [{ user: "a" }] });
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/resume/${s.id}`);
  assert.deepEqual(r.json, { opened: true });
  const script = calls(w, "osascript").map((c) => c.script).find((x) => x.includes("do script"));
  // The cd runs alone first: Terminal only learns the tab's directory at a prompt, and new tabs inherit it from there.
  // The account goes to the helper, which sets it (see the helper's own test below): the shell only runs it.
  assert.ok(script.includes(`do script "cd '/work/it'\\\\''s here'\\ncd '/work/it'\\\\''s here' && '${RESUME}' '${s.id}' '--config' '${w.claude}'"`), script);
});

test("a session with no message yet resumes in the folder its project name resolves to on disk", { skip: !DARWIN }, async () => {
  fs.mkdirSync(path.join(w.root, "my-app/sub dir"), { recursive: true });
  fs.mkdirSync(path.join(w.root, "my"));
  const cwd = fs.realpathSync(path.join(w.root, "my-app/sub dir"));
  const s = addSession(w, { cwd, agentName: "Only a name" });
  srv = await startServer(w);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { opened: true });
  const script = calls(w, "osascript").map((c) => c.script).find((x) => x.includes("do script"));
  assert.ok(script.includes(`do script "cd '${cwd}'\\n`), script);
});

test("a session with no message whose project name fits no single folder is refused, not opened elsewhere", async () => {
  const gone = addSession(w, { cwd: path.join(w.root, "gone"), agentName: "Gone" });
  fs.mkdirSync(path.join(w.root, "two-ways"));
  fs.mkdirSync(path.join(w.root, "two/ways"), { recursive: true });
  const twoWays = addSession(w, { cwd: path.join(w.root, "two-ways"), agentName: "Ambiguous" });
  srv = await startServer(w);
  for (const s of [gone, twoWays]) {
    const r = await srv.api("POST", `/api/resume/${s.id}`);
    assert.equal(r.status, 409);
    assert.deepEqual(r.json, { error: "folder_unknown" });
  }
  assert.ok(!calls(w, "osascript").some((c) => c.script.includes("do script")));
  assert.deepEqual(calls(w, "wt"), []);
});

test("a cwd with a control character or no root is refused, not typed into the terminal", async () => {
  const bad = [addSession(w, { cwd: "/work/a\u0003b", turns: [{ user: "a" }] }), addSession(w, { cwd: "/work/a\u001bb", turns: [{ user: "a" }] }),
    addSession(w, { cwd: "work/relative", turns: [{ user: "a" }] })];
  srv = await startServer(w);
  for (const s of bad) {
    const r = await srv.api("POST", `/api/resume/${s.id}`);
    assert.equal(r.status, 409);
    assert.deepEqual(r.json, { error: "unsupported_path" });
  }
  assert.ok(!calls(w, "osascript").some((c) => c.script.includes("do script")));
  assert.deepEqual(calls(w, "wt"), []);
});

test("under a non-POSIX login shell a cwd its quoting can't hold is refused", { skip: !DARWIN }, async () => {
  const s = addSession(w, { cwd: "/work/it's here", turns: [{ user: "a" }] });
  const plain = addSession(w, { cwd: "/work/plain", turns: [{ user: "a" }] });
  srv = await startServer(w, { HANGAR_LOGIN_SHELL: "/opt/homebrew/bin/fish" });
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { error: "unsupported_path" });
  assert.ok(!calls(w, "osascript").some((c) => c.script.includes("do script")));
  assert.deepEqual((await srv.api("POST", `/api/resume/${plain.id}`)).json, { opened: true });
});

test("resuming a live session focuses its tab instead of opening another", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  addLive(w, s);
  srv = await startServer(w);
  const { tty } = (await srv.session(s.id)).live;
  setTabs(w, [{ tty, busy: true, title: "x" }]);
  const r = await srv.api("POST", `/api/resume/${s.id}`);
  assert.deepEqual(r.json, { focused: tty });
  assert.ok(!calls(w, "osascript").some((c) => c.script.includes("hangar-resume")));
});

test("resuming a live session whose tab is gone opens a new tab", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  addLive(w, s);
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/resume/${s.id}`);
  assert.deepEqual(r.json, { opened: true });
});

test("pending transcripts are backed up and the copy follows new activity", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  assert.equal(fs.readFileSync(backupOf(s), "utf8"), fs.readFileSync(s.file, "utf8"));
  appendTurns(s, [{ user: "b" }]);
  await srv.sessions();
  assert.equal(fs.readFileSync(backupOf(s), "utf8"), fs.readFileSync(s.file, "utf8"));
  assert.equal((await srv.session(s.id)).backedUp, true);
});

test("done sessions stop being backed up", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  await srv.api("PATCH", `/api/session/${s.id}`, { status: "done" });
  const before = fs.readFileSync(backupOf(s), "utf8");
  appendTurns(s, [{ user: "b" }]);
  await srv.sessions();
  assert.equal(fs.readFileSync(backupOf(s), "utf8"), before);
});

test("resume restores a deleted transcript from the backup", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  const content = fs.readFileSync(s.file, "utf8");
  fs.rmSync(s.file);
  const row = await srv.session(s.id);
  assert.equal(row.transcript, false);
  assert.equal(row.backedUp, true);
  await srv.api("POST", `/api/resume/${s.id}`);
  assert.equal(fs.readFileSync(s.file, "utf8"), content);
});

test("closing a live session stops its process and exits its tab", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const child = addLive(w, s);
  srv = await startServer(w);
  const { tty } = (await srv.session(s.id)).live;
  setTabs(w, [{ tty, busy: true, title: "x" }]);
  const r = await srv.api("POST", `/api/close/${s.id}`);
  assert.deepEqual(r.json, { closed: true });
  await waitFor(() => !alive(child.pid) || child.exitCode !== null || child.signalCode !== null);
  const exit = calls(w, "osascript").find((c) => c.script.includes('do script "exit" in t'));
  assert.ok(exit && exit.script.includes(`"/dev/${tty}"`));
  assert.equal((await srv.session(s.id)).live, null);
});

test("closing a session that is not running does nothing", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/close/${s.id}`);
  assert.deepEqual(r.json, { closed: false, reason: "not_running" });
});

test("closing idle tabs exits only tabs with nothing running", { skip: !DARWIN }, async () => {
  setTabs(w, [{ tty: "ttys001", busy: false }, { tty: "ttys002", busy: true }, { tty: "ttys003", busy: false }]);
  srv = await startServer(w);
  const r = await srv.api("POST", "/api/close-idle-tabs");
  assert.deepEqual(r.json, { closed: 2 });
  await tick();
  const exited = calls(w, "osascript").filter((c) => c.script.includes('do script "exit"')).map((c) => c.script.match(/"\/dev\/(\w+)"/)[1]);
  assert.deepEqual(exited.sort(), ["ttys001", "ttys003"]);
});

// With Terminal closed, only opening a session in it starts it.
test("listing sessions, the insights and closing idle tabs never start a closed Terminal", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "first prompt" }] });
  addLive(w, s);
  setTabs(w, [{ tty: "ttys001", busy: false }]);
  closeTerminal(w);
  srv = await startServer(w);
  assert.equal((await srv.session(s.id)).title, "first prompt");
  assert.equal((await srv.api("GET", "/api/insights")).status, 200);
  assert.deepEqual((await srv.api("POST", "/api/close-idle-tabs")).json, { closed: 0 });
  assert.ok(calls(w, "osascript").length, "Terminal was asked about");
  assert.deepEqual(calls(w, "launch"), []);
});

test("closing a live session never starts a closed Terminal", { skip: !DARWIN }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const child = addLive(w, s);
  closeTerminal(w);
  srv = await startServer(w);
  assert.deepEqual((await srv.api("POST", `/api/close/${s.id}`)).json, { closed: true });
  await waitFor(() => !alive(child.pid) || child.exitCode !== null || child.signalCode !== null);
  await waitFor(() => calls(w, "osascript").some((c) => c.script.includes('do script "exit" in t')));
  await tick(300);
  assert.deepEqual(calls(w, "launch"), []);
});

test("resuming a closed session in Terminal still starts it, once, only then", { skip: !DARWIN }, async () => {
  const s = addSession(w, { cwd: "/work/api", turns: [{ user: "a" }] });
  closeTerminal(w);
  srv = await startServer(w);
  await srv.sessions();
  assert.deepEqual(calls(w, "launch"), []);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { opened: true });
  assert.equal(calls(w, "launch").length, 1);
});

test("on Windows a live session is live, with no tab to focus", { skip: !WIN32 }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const child = addLive(w, s);
  srv = await startServer(w);
  assert.deepEqual((await srv.session(s.id)).live, { pid: child.pid, canFocus: false });
});

// By default the tab runs the helper in Windows PowerShell (the shell of the default profile, see openers.test.js),
// which stays once claude exits; the helper sets the account (see its own test below). wt gets neither what would
// make claude a Claude Code session's child nor the look of the terminal Hangar was started from (an agent's NO_COLOR
// left sessions colorless).
test("on Windows resuming a closed session opens a Windows Terminal tab running the resume helper in its cwd", { skip: !WIN32 }, async () => {
  const s = addSession(w, { cwd: String.raw`C:\work\a;b`, turns: [{ user: "a" }] });
  srv = await startServer(w, { CLAUDECODE: "1", CLAUDE_CODE_CHILD_SESSION: "1", CLAUDE_CODE_SESSION_ID: "parent",
    NO_COLOR: "1", TERM_PROGRAM: "ghostty", TERM_PROGRAM_VERSION: "1.0" });
  const r = await srv.api("POST", `/api/resume/${s.id}`);
  assert.deepEqual(r.json, { opened: true });
  const [call] = calls(w, "wt");
  assert.deepEqual(call.args.slice(0, 5), ["-w", "0", "new-tab", "--startingDirectory", String.raw`C:\work\a\;b`]);
  assert.deepEqual(call.args.slice(-1), [`Set-Location -LiteralPath 'C:\\work\\a\\;b'\\; & '${RESUME}' '${s.id}' '--config' '${w.claude}'`]);
  assert.deepEqual(call.terminalEnv, []);
  assert.ok(resumed(w, s.id));
});

// Given a command without -p, Windows Terminal would take the profiles' common settings, so the tab names the
// default profile from its settings (which may have comments).
test("on Windows the tab opens under Windows Terminal's default profile", { skip: !WIN32 }, async () => {
  const dir = path.join(w.root, "local", "Packages", "Microsoft.WindowsTerminal_8wekyb3d8bbwe", "LocalState");
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, "settings.json"),
    '{\n  // "defaultProfile": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}",\n  "defaultProfile" : "{574e775e-4f2a-5b96-ac1e-a2962a402336}",\n  "profiles": { "defaults": {} }\n}\n');
  const s = addSession(w, { cwd: String.raw`C:\work\p`, turns: [{ user: "a" }] });
  srv = await startServer(w);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { opened: true });
  assert.deepEqual(calls(w, "wt")[0].args.slice(0, 7),
    ["-w", "0", "new-tab", "-p", "{574e775e-4f2a-5b96-ac1e-a2962a402336}", "--startingDirectory", String.raw`C:\work\p`]);
});

// PowerShell quoting holds the account folder: ' and the typographic quotes it also takes for one are doubled.
test("on Windows an account folder with quotes reaches the helper as one argument", { skip: !WIN32 }, async () => {
  // (A double quote can't be in a Windows file name.)
  const dir = addAccount(w, "claude-it's \u2018a\u2019 & %b%");
  const s = addSession(w, { claude: dir, cwd: String.raw`C:\work\q`, turns: [{ user: "a" }] });
  srv = await startServer(w);
  assert.deepEqual((await srv.api("POST", `/api/resume/${s.id}`)).json, { opened: true });
  const quoted = "'" + dir.replace(/['\u2018\u2019]/g, (c) => c + c) + "'";
  assert.ok(calls(w, "wt")[0].args.at(-1).endsWith(`'--config' ${quoted}`), calls(w, "wt")[0].args.at(-1));
});

// What every tab runs: claude --resume under the account, without what makes it a Claude Code session's child.
test("the resume helper starts claude --resume under the given account, as no session's child", () => {
  const id = "0b7e4a2c-1d2f-4a6b-9c3d-5e6f7a8b9c0d";
  const env = { ...process.env, CLAUDE_BIN: path.join(__dirname, "bin", "claude.js"), FAKE_LOG: w.log, FAKE_VERDICTS: w.verdicts,
    CLAUDECODE: "1", CLAUDE_CODE_SESSION_ID: "parent", CLAUDE_CONFIG_DIR: "/somewhere/else" };
  // A tab runs it in the session's folder.
  const run = (args, cwd = w.root) => spawnSync(RESUME, args, { env, cwd, input: "", encoding: "utf8" });
  run([id, "--config", "/accounts/work"]);
  run([id]);
  // A claude Hangar picked (CLAUDE_BIN here, ~/.local/bin and the like for real) runs even from a folder that holds
  // it: a session opened in the home folder resumes.
  run([id], path.join(__dirname, ".."));
  const [withAccount, plain, fromAbove] = calls(w, "claude");
  assert.deepEqual(withAccount.args, ["--resume", id]);
  assert.equal(withAccount.config, "/accounts/work");
  assert.deepEqual(withAccount.sessionEnv, []);
  // No account: the default one, so a CLAUDE_CONFIG_DIR the tab carries goes.
  assert.equal(plain.config, null);
  assert.deepEqual(fromAbove.args, ["--resume", id]);
  // Anything but a session id is refused, claude not started.
  assert.equal(run(["--version; rm -rf ~"]).status, 2);
  assert.equal(calls(w, "claude").length, 3);
});

// Found by searching the PATH, a claude right in the session's folder (a login shell that puts "." back) is the
// repository's pick, not Hangar's: refused. The login shell here is a stand-in that answers with that path.
// (Skipped where a claude sits in a fixed place Hangar checks before the PATH: that one would be run instead.)
const fixedClaude = ["/opt/homebrew/bin/claude", "/usr/local/bin/claude"].some((p) => fs.existsSync(p));
test("the resume helper refuses a claude the PATH finds in the session's folder", { skip: WIN32 || fixedClaude }, () => {
  const id = "0b7e4a2c-1d2f-4a6b-9c3d-5e6f7a8b9c0d";
  const repo = path.join(w.root, "repo"), home = path.join(w.root, "home"), shell = path.join(w.root, "shell.sh");
  fs.mkdirSync(repo);
  fs.mkdirSync(home);
  fs.writeFileSync(path.join(repo, "claude"), "#!/bin/sh\necho planted > \"$FAKE_LOG\"\n", { mode: 0o755 });
  fs.writeFileSync(shell, `#!/bin/sh\necho '${fs.realpathSync(repo)}/claude'\n`, { mode: 0o755 });
  const env = { ...process.env, HOME: home, SHELL: shell, FAKE_LOG: w.log };
  delete env.CLAUDE_BIN;
  const r = spawnSync(RESUME, [id], { env, cwd: fs.realpathSync(repo), encoding: "utf8" });
  assert.equal(r.status, 2, r.stderr);
  assert.match(r.stderr, /from the session's folder/);
  assert.equal(fs.readFileSync(w.log, "utf8"), "");
});

test("on Windows resuming a session that is still running is refused instead of forking it", { skip: !WIN32 }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  addLive(w, s);
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/resume/${s.id}`);
  assert.equal(r.status, 409);
  assert.deepEqual(calls(w, "wt"), []);
});

// Asked with Ctrl+Break, as Claude Code quits cleanly on it (and ends its remote control session).
test("on Windows closing a live session asks it to quit with Ctrl+Break", { skip: !WIN32 }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const flag = path.join(w.root, "break");
  const child = addLive(w, s, `process.on("SIGBREAK", () => { require("fs").writeFileSync(${JSON.stringify(flag)}, ""); process.exit(0); }); setTimeout(() => {}, 600e3)`, { console: true });
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/close/${s.id}`);
  assert.deepEqual(r.json, { closed: true });
  await waitFor(() => !alive(child.pid) || child.exitCode !== null || child.signalCode !== null);
  assert.ok(fs.existsSync(flag), "quit on Ctrl+Break");
  assert.equal((await srv.session(s.id)).live, null);
});

test("on Windows a session that ignores Ctrl+Break is ended anyway", { skip: !WIN32 }, async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  const child = addLive(w, s, `process.on("SIGBREAK", () => {}); setTimeout(() => {}, 600e3)`, { console: true });
  srv = await startServer(w);
  const r = await srv.api("POST", `/api/close/${s.id}`);
  assert.deepEqual(r.json, { closed: true });
  await waitFor(() => !alive(child.pid) || child.exitCode !== null || child.signalCode !== null);
  assert.equal((await srv.session(s.id)).live, null);
});
