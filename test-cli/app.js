// The real desktop app and the real hangar-cli over a throwaway world, for the specs here. Each world is a single
// instance of its own (HANGAR_INSTANCE): its commands reach its app, never the installed one nor another spec's.
const { execFileSync, spawn, spawnSync } = require("node:child_process");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { BIN, DARWIN, ROOT, WIN32, cleanup, makeWorld, stopApp, waitFor } = require("../test/helpers");
const { noRelay, startRelay } = require("../test/relay");

const EXE = WIN32 ? ".exe" : "";
// HANGAR_APP_DIR: the folder of a packaged app, instead of the debug build.
const DIR = process.env.HANGAR_APP_DIR || path.join(ROOT, "target/debug");
const CLI = path.join(DIR, "hangar-cli" + EXE);
const APP = [path.join(DIR, "Hangar" + EXE), path.join(DIR, "hangar" + EXE)].find((p) => fs.existsSync(p));

// The test runner ends a file that takes too long with a signal, which by itself skips what runs on exit.
process.once("SIGTERM", () => process.exit(1));

function makeApp() {
  const w = makeWorld(), running = new Set();
  const tmp = path.join(w.root, "tmp"), hc = path.join(w.root, "hc.json");
  fs.mkdirSync(tmp);
  fs.writeFileSync(hc, "[]");
  const env = () => ({
    ...process.env,
    HANGAR_INSTANCE: "t" + path.basename(w.root).replace(/[^A-Za-z0-9]/g, ""),
    HANGAR_WEBVIEW_DATA: path.join(w.root, "webview"),
    HANGAR_WINDOW_OFFSCREEN: "1",
    HANGAR_CLAUDE_DIRS: w.accounts.join(path.delimiter),
    HANGAR_DATA_DIR: w.data,
    HANGAR_OSASCRIPT: path.join(BIN, "osascript.js"),
    HANGAR_WT: path.join(BIN, "wt.js"),
    HANGAR_OPEN: path.join(BIN, "open.js"),
    HANGAR_CONSOLE: path.join(BIN, "console.js"),
    HANGAR_APPS_DIR: path.join(w.root, "apps"),
    HANGAR_HC: path.join(BIN, "hc.js"),
    HANGAR_HERDR_APP: "",
    HANGAR_LOGIN_SHELL: "/bin/zsh",
    CLAUDE_BIN: path.join(BIN, "claude.js"),
    FAKE_HC: hc,
    FAKE_LOG: w.log,
    FAKE_TABS: w.tabs,
    FAKE_VERDICTS: w.verdicts,
    HANGAR_CLASSIFY_START_MS: "3600000",
    NODE_NO_WARNINGS: "1",
    // The reply files go in the temp folder: the world's.
    TMPDIR: tmp, TEMP: tmp, TMP: tmp,
    ...a.env,
  });
  // A program run to its end: { code, out, err }; `input` goes to its stdin, `onOut` sees what it prints so far.
  const exec = (exe, args, { input = "", onOut } = {}) => new Promise((resolve, reject) => {
    const p = spawn(exe, args, { env: env(), stdio: ["pipe", "pipe", "pipe"] });
    running.add(p);
    p.on("close", () => running.delete(p));
    let out = "", err = "";
    p.stdout.setEncoding("utf8").on("data", (d) => { out += d; onOut?.(out); });
    p.stderr.setEncoding("utf8").on("data", (d) => { err += d; });
    p.on("error", reject);
    p.on("close", (code) => resolve({ code, out, err }));
    p.stdin.on("error", () => {});
    p.stdin.end(input);
  });
  const a = {
    w, hc, tmp, exec,
    env: {},
    // hangar-cli with these words.
    cli: (args, opts) => exec(CLI, args, opts),
    // The same, which has to work; its answer.
    async ok(...args) {
      const r = await a.cli(args);
      if (r.code !== 0) throw new Error(`hangar-cli ${args.join(" ")}: exit ${r.code}\n${r.out}${r.err}`);
      return JSON.parse(r.out);
    },
    // The app's own executable, with one of its flags.
    flag: (args, opts) => exec(APP, args, opts),
    // The app, started by the spec rather than by a command, up and answering. A command before it has its core open
    // could start another.
    async launch(args = []) {
      a.proc = spawn(APP, args, { env: env(), stdio: "ignore" });
      a.exited = new Promise((r) => a.proc.on("exit", r));
      await waitFor(() => fs.existsSync(path.join(w.data, "state.db")), { timeout: 60000 });
      await a.ok("app", "status");
    },
    session: async (id) => (await a.ok("session", "list")).find((s) => s.id === id),
    async stop() {
      if (a.proc) await stopApp(a.proc);
      // Started by a command, it is nobody's child here: it quits by command too. One already gone isn't started again.
      else if (a.up) await a.cli(["app", "quit"]).then(() => new Promise((r) => setTimeout(r, 1500)));
      cleanup(w);
    },
  };
  // Whatever became of the spec (a timeout, a quit that didn't), none of the world's apps outlives it. One a command
  // started isn't our child: its arguments name the world.
  process.on("exit", () => {
    for (const p of [a.proc, ...running]) p?.kill("SIGKILL");
    if (!WIN32) spawnSync("pkill", ["-9", "-f", `--reply .*${path.basename(w.root)}/`]);
  });
  return a;
}

// Whether macOS has the screen locked: no window is minimized then, whoever asks.
const locked = () => DARWIN && /"CGSSessionScreenIsLocked"\s*=\s*Yes/.test(execFileSync("ioreg", ["-n", "Root", "-d1"], { encoding: "utf8" }));

// An odahcam account of the spec's own, over a local relay, and its machines: apps signed in to it, each with an
// identity of its own.
async function makeAccount() {
  if (noRelay) throw new Error(noRelay);
  const relay = await startRelay(), apps = [];
  return {
    relay,
    async machine() {
      const a = makeApp();
      apps.push(a);
      a.env = relay.env(fs.mkdtempSync(path.join(a.w.root, "secrets-")));
      await a.launch();
      assert.equal((await a.ok("machine", "list")).link.state, "signed_out");
      const { url } = await a.ok("machine", "sign-in");
      // The browser brings the link back by starting the app with it.
      await a.flag([relay.callback(url)]);
      return a;
    },
    // The machine's view of the account, once it is as `pred` says.
    until: (a, pred, what) => waitFor(async () => { const s = await a.ok("machine", "list"); return pred(s) && s; }, { timeout: 30000, every: 300 })
      .catch(async () => { throw new Error(`timed out waiting for ${what}: ${JSON.stringify(await a.ok("machine", "list"))}`); }),
    async stop() {
      for (const a of apps) await a.stop();
      relay.stop();
    },
  };
}

const ID = "0b0e7c1a-1111-4222-8333-944445555666";
// A value of each kind the help names, and a command's words with these of its arguments given.
const sample = (v) => v === "SESSION_ID" ? ID : v.startsWith("DAYS") ? "90" : v.startsWith("background|") ? "background" : v.includes("|") ? v.split("|")[0] : "x";
const words = (c, args = c.args) => [...c.command.split(" "), ...args.flatMap((a) => [...(a.name.startsWith("--") ? [a.name] : []), ...(a.values ? [sample(a.values)] : [])])];

// A machine's name as compared: some systems add the local domain, or change the case.
const hostname = (n = os.hostname()) => n.split(".")[0].toLowerCase();

module.exports = { APP, CLI, ID, hostname, locked, makeAccount, makeApp, waitFor, words };
