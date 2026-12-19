// The real desktop app and the real hangar-cli over a throwaway world, for the specs here. Each world is a single
// instance of its own (HANGAR_INSTANCE): its commands reach its app, never the installed one nor another spec's.
const { execFileSync, spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const { BIN, DARWIN, ROOT, WIN32, cleanup, makeWorld, stopApp, waitFor } = require("../test/helpers");

const EXE = WIN32 ? ".exe" : "";
// HANGAR_APP_DIR: the folder of a packaged app, instead of the debug build.
const DIR = process.env.HANGAR_APP_DIR || path.join(ROOT, "target/debug");
const CLI = path.join(DIR, "hangar-cli" + EXE);
const APP = [path.join(DIR, "Hangar" + EXE), path.join(DIR, "hangar" + EXE)].find((p) => fs.existsSync(p));

function makeApp() {
  const w = makeWorld();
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
  return a;
}

// Whether macOS has the screen locked: no window is minimized then, whoever asks.
const locked = () => DARWIN && /"CGSSessionScreenIsLocked"\s*=\s*Yes/.test(execFileSync("ioreg", ["-n", "Root", "-d1"], { encoding: "utf8" }));

module.exports = { APP, CLI, locked, makeApp, waitFor };
