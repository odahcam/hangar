// Test harness: a throwaway ~/.claude ("world"), fake osascript/wt/claude binaries, and a real server process per test.
const { spawn, execFileSync } = require("node:child_process");
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const ROOT = path.join(__dirname, "..");
const BIN = path.join(__dirname, "bin");
// The core over HTTP (core/src/bin/hangar-server.rs); `npm test` builds it first. HANGAR_SERVER points at another build.
const SERVER = process.env.HANGAR_SERVER || path.join(ROOT, "target/debug", "hangar-server" + (process.platform === "win32" ? ".exe" : ""));
// The resume helper a terminal tab runs (core/src/bin/hangar-resume.rs): the server finds it beside itself.
const RESUME = path.join(path.dirname(SERVER), "hangar-resume" + (process.platform === "win32" ? ".exe" : ""));
const HOUR = 36e5, DAY = 864e5;
// Terminal features differ per OS (see core/src/platform); tests of one OS's terminal skip on the others.
const DARWIN = process.platform === "darwin", WIN32 = process.platform === "win32";

const ago = (ms) => new Date(Date.now() - ms).toISOString();

function makeWorld() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "hangar-test-"));
  const w = {
    root,
    claude: path.join(root, "claude"),
    data: path.join(root, "data"),
    log: path.join(root, "calls.jsonl"),
    tabs: path.join(root, "tabs.tsv"),
    verdicts: path.join(root, "verdicts.json"),
    children: [],
  };
  w.accounts = [w.claude];
  fs.mkdirSync(path.join(w.claude, "projects"), { recursive: true });
  fs.mkdirSync(path.join(w.claude, "sessions"));
  fs.writeFileSync(w.log, "");
  fs.writeFileSync(w.tabs, "");
  fs.writeFileSync(w.verdicts, "[]");
  return w;
}

// Another account: a config dir of its own, which the server scans next to w.claude (unless `scanned` is false,
// for a folder the user adds by hand).
function addAccount(w, name, { scanned = true } = {}) {
  const dir = path.join(w.root, name);
  fs.mkdirSync(path.join(dir, "projects"), { recursive: true });
  fs.mkdirSync(path.join(dir, "sessions"));
  if (scanned) w.accounts.push(dir);
  return dir;
}

// Builds transcript records the way Claude Code writes them.
function userRec(s, text, at, extra = {}) {
  return { type: "user", isSidechain: false, turnOrigin: "human", cwd: s.cwd, gitBranch: s.branch, sessionId: s.id, timestamp: at,
    message: { role: "user", content: text }, ...extra };
}
function assistantRec(s, text, at, usage = {}, msgId = "msg_" + crypto.randomBytes(6).toString("hex")) {
  return { type: "assistant", sessionId: s.id, timestamp: at,
    message: { id: msgId, role: "assistant", content: [{ type: "text", text }],
      usage: { input_tokens: 10, cache_creation_input_tokens: 0, cache_read_input_tokens: 0, output_tokens: 5, ...usage } } };
}

// turns: [{ user: "text" } | { assistant: "text", usage } | { raw: record }], spread over time ending at `endAgo`.
function addSession(w, { id = crypto.randomUUID(), claude = w.claude, cwd = "/work/acme/app", branch = "main", agentName, aiTitle, turns = [], endAgo = 2 * HOUR } = {}) {
  const s = { id, cwd, branch, claude };
  const dir = path.join(claude, "projects", cwd.replace(/[^A-Za-z0-9]/g, "-"));
  fs.mkdirSync(dir, { recursive: true });
  const file = path.join(dir, id + ".jsonl");
  const lines = [];
  if (aiTitle) lines.push({ type: "ai-title", aiTitle, sessionId: id });
  if (agentName) lines.push({ type: "agent-name", agentName, sessionId: id });
  turns.forEach((t, i) => {
    const at = ago(endAgo + (turns.length - 1 - i) * 60e3);
    if (t.raw) lines.push({ ...t.raw, timestamp: t.raw.timestamp ?? at });
    else if (t.user !== undefined) lines.push(userRec(s, t.user, at, t.extra));
    else lines.push(assistantRec(s, t.assistant, at, t.usage, t.msgId));
  });
  fs.writeFileSync(file, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
  return { ...s, file };
}

function appendTurns(session, turns) {
  const lines = turns.map((t) => t.user !== undefined
    ? userRec(session, t.user, new Date().toISOString())
    : assistantRec(session, t.assistant, new Date().toISOString(), t.usage, t.msgId));
  fs.appendFileSync(session.file, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
}

// A "live" session: a real process registered the way Claude Code does in ~/.claude/sessions.
// `code` is what the session's process runs (by default, it just waits). With `console`, on Windows it gets a (hidden)
// console of its own, as in a terminal tab: closing it sends Ctrl+Break to its console, which mustn't reach the test
// runner's. (Node's `detached` gives no console at all there, so it's started by PowerShell.)
function addLive(w, session, code = "setTimeout(() => {}, 600e3)", { console = false } = {}) {
  let child;
  if (console && WIN32) {
    const file = path.join(w.root, `live-${session.id}.js`);
    fs.writeFileSync(file, code);
    const ps = `(Start-Process -FilePath '${process.execPath}' -ArgumentList '"${file}"' -WindowStyle Hidden -PassThru).Id`;
    const pid = Number(execFileSync("powershell.exe", ["-NoProfile", "-Command", ps], { encoding: "utf8" }).trim());
    child = { pid, exitCode: null, signalCode: null, kill() { try { process.kill(pid); } catch {} } };
  } else {
    child = spawn(process.execPath, ["-e", code], { stdio: "ignore" });
  }
  w.children.push(child);
  fs.writeFileSync(path.join(session.claude ?? w.claude, "sessions", child.pid + ".json"),
    JSON.stringify({ pid: child.pid, sessionId: session.id, cwd: session.cwd }));
  return child;
}

// Terminal tabs the fake osascript reports: [{ tty, busy, title }].
function setTabs(w, tabs) {
  fs.writeFileSync(w.tabs, tabs.map((t) => `/dev/${t.tty}\t${t.busy}\t${t.title ?? ""}`).join("\n"));
}

// Verdict rules for the fake claude: first rule whose `match` occurs in the prompt wins.
function setVerdicts(w, rules) {
  fs.writeFileSync(w.verdicts, JSON.stringify(rules));
}

function calls(w, bin) {
  return fs.readFileSync(w.log, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)).filter((c) => !bin || c.bin === bin);
}

// What macOS's Terminal or iTerm2 was asked to run (the fake osascript logs the script's text), the window's AppleScript
// with it; the path is all that's typed: no quote, nothing a shell would read otherwise.
function ran(w, app = "Terminal") {
  const c = calls(w, "osascript").find((c) => c.script.includes(`tell application "${app}"`) && c.run);
  if (c) assert.match(c.script.match(/(?:do script|command) "([^"]+)"/)[1], /^[A-Za-z0-9/._-]+$/);
  return c;
}

// Whether this OS's terminal was asked to run the resume helper for session `id`.
function resumed(w, id) {
  return calls(w).some((c) => c.bin === "osascript" ? (c.run ?? "").includes(`hangar-resume' '${id}'`)
    : c.bin === "wt" && /hangar-resume(\.exe)?'? /.test(c.args.join(" ")) && c.args.join(" ").includes(id));
}

async function startServer(w, env = {}, { bin = SERVER, args = [], startTimeout = 15000 } = {}) {
  const proc = spawn(bin, args, {
    env: {
      ...process.env,
      HANGAR_PORT: "0",
      HANGAR_CLAUDE_DIRS: w.accounts.join(path.delimiter),
      HANGAR_DATA_DIR: w.data,
      HANGAR_WEB_DIR: path.join(ROOT, "web"),
      HANGAR_OSASCRIPT: path.join(BIN, "osascript.js"),
      HANGAR_WT: path.join(BIN, "wt.js"),
      HANGAR_OPEN: path.join(BIN, "open.js"),
      HANGAR_CONSOLE: path.join(BIN, "console.js"),
      // The terminal apps found (macOS bundles): the world's, not the machine's.
      HANGAR_APPS_DIR: path.join(w.root, "apps"),
      // Where Windows Terminal's settings are looked up: the world's, not the machine's.
      LOCALAPPDATA: path.join(w.root, "local"),
      CLAUDE_BIN: path.join(BIN, "claude.js"),
      FAKE_LOG: w.log,
      FAKE_TABS: w.tabs,
      FAKE_VERDICTS: w.verdicts,
      HANGAR_CLASSIFY_START_MS: "3600000",
      // Quoting tests assume a POSIX login shell, whatever the machine running them uses.
      HANGAR_LOGIN_SHELL: "/bin/zsh",
      // The scripts Terminal and iTerm2 are asked to run (nothing runs them here) stay in the world.
      TMPDIR: w.root,
      NODE_NO_WARNINGS: "1",
      ...env,
    },
    stdio: ["ignore", "pipe", "pipe"],
    // Own process group, so stop() also takes down fake binaries the server spawned for in-flight requests.
    // (On Windows `detached` would mean a console window; taskkill /T walks the tree instead.)
    detached: !WIN32,
  });
  let stderr = "";
  proc.stderr.on("data", (d) => { stderr += d; });
  async function stop() {
    proc.removeAllListeners("exit");
    const exited = new Promise((r) => proc.once("exit", r));
    if (proc.exitCode !== null || proc.signalCode !== null) return;
    try {
      if (WIN32) execFileSync("taskkill", ["/pid", String(proc.pid), "/t", "/f"], { stdio: "ignore" });
      else process.kill(-proc.pid, "SIGKILL");
    } catch {}
    await exited;
  }
  // A server that doesn't come up is stopped: left running, its pipes would keep the test process from ever ending.
  const port = await new Promise((resolve, reject) => {
    let out = "";
    const timer = setTimeout(() => reject(new Error("server did not start: " + stderr)), startTimeout);
    proc.stdout.on("data", (d) => {
      out += d;
      const m = out.match(/HANGAR_PORT=(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    });
    proc.on("exit", (code) => { clearTimeout(timer); reject(new Error(`server exited ${code}: ${stderr}`)); });
  }).catch(async (e) => { await stop(); throw e; });
  const base = `http://127.0.0.1:${port}`;
  async function api(method, p, body, headers = {}) {
    const res = await fetch(base + p, {
      method,
      headers: { "x-hangar": "1", "content-type": "application/json", ...headers },
      body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body),
    });
    const text = await res.text();
    let json;
    try { json = JSON.parse(text); } catch { json = undefined; }
    return { status: res.status, json, text, headers: res.headers };
  }
  const sessions = async () => (await api("GET", "/api/sessions")).json;
  const session = async (id) => (await sessions()).find((s) => s.id === id);
  return { port, base, api, sessions, session, stop, stderr: () => stderr };
}

// Stops a desktop app process. On Windows it is asked to close first (WM_CLOSE): its webview's browser processes
// are not its children, so only a clean quit takes them down and frees the profile. Killed if it doesn't comply.
async function stopApp(proc) {
  if (proc.exitCode !== null || proc.signalCode !== null) return;
  const gone = new Promise((r) => proc.once("exit", r));
  const kill = (force) => {
    try {
      if (WIN32) execFileSync("taskkill", ["/pid", String(proc.pid), "/t", ...(force ? ["/f"] : [])], { stdio: "ignore" });
      else proc.kill(force ? "SIGKILL" : "SIGTERM");
    } catch {}
  };
  kill(false);
  const timer = setTimeout(() => kill(true), 5000);
  await gone;
  clearTimeout(timer);
}

function cleanup(w) {
  for (const c of w.children) c.kill();
  // A webview lets go of its profile a few seconds after its app exits, and Windows locks open files. A world still
  // locked after that is left to the OS temp cleanup rather than failing the test. (The backoff is linear: 10 retries
  // wait up to ~14s in all; 60 would wait 7.6 minutes.)
  try { fs.rmSync(w.root, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 }); }
  catch (e) { if (!["EPERM", "EBUSY", "ENOTEMPTY"].includes(e.code)) throw e; }
}

async function waitFor(fn, { timeout = 10000, every = 100 } = {}) {
  const end = Date.now() + timeout;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error("waitFor timed out");
    await new Promise((r) => setTimeout(r, every));
  }
}

module.exports = { stopApp, ROOT, BIN, RESUME, HOUR, DAY, DARWIN, WIN32, resumed, ran, ago, makeWorld, addAccount, addSession, appendTurns, addLive, setTabs, setVerdicts, calls, startServer, cleanup, waitFor };
