// hangar-cli end to end, on macOS and Windows: the real command talking to the real desktop app over a fixture world.
// Run with `npm run test:cli`.
const { test, before, after, describe } = require("node:test");
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const { DARWIN, ROOT, WIN32, addAccount, addLive, addSession, calls, resumed, setTabs, setVerdicts } = require("../test/helpers");
const { CLI, locked, makeApp, waitFor } = require("./app");

const ID = "0b0e7c1a-1111-4222-8333-944445555666";
// A word for each kind of value the help names, and a command's words with every argument given.
const sample = (v) => v === "SESSION_ID" ? ID : v.startsWith("DAYS") ? "90" : v.startsWith("background|") ? "background" : v.includes("|") ? v.split("|")[0] : "x";
const words = (c, args = c.args) => [...c.command.split(" "), ...args.flatMap((a) => [...(a.name.startsWith("--") ? [a.name] : []), ...(a.values ? [sample(a.values)] : [])])];

describe("the command line by itself, with no app", () => {
  let a, table;
  before(async () => { a = makeApp(); table = JSON.parse((await a.cli(["help", "--json"])).out); });
  after(() => {
    assert.ok(!fs.existsSync(a.w.data), "none of these started the app");
    return a.stop();
  });

  test("help lists every command, a group's, or one command's arguments", async () => {
    const all = await a.cli(["help"]);
    assert.equal(all.code, 0);
    for (const c of table) assert.ok(all.out.includes(c.command) && all.out.includes(c.about), c.command);
    for (const none of [[], ["--help"], ["-h"]]) assert.equal((await a.cli(none)).out, all.out, none.join());
    const group = (await a.cli(["help", "session"])).out;
    assert.ok(group.includes("session close") && !group.includes("account list"));
    const one = (await a.cli(["help", "session", "set"])).out;
    for (const s of ["--status", "todo|doing|done", "--note", "--machine"]) assert.ok(one.includes(s), s);
    assert.equal((await a.cli(["session", "set", ID, "--help"])).out, one);
  });

  test("help on something that isn't a command says so", async () => {
    const r = await a.cli(["help", "session", "explode"]);
    assert.deepEqual([r.code, r.out], [2, ""]);
    assert.match(r.err, /no such command: session explode/);
  });

  test("--version is the app's", async () => {
    assert.equal((await a.cli(["--version"])).out.trim(), `hangar-cli ${require("../package.json").version}`);
  });

  test("a wrong command line is refused, with exit code 2 and where to look", async () => {
    for (const [args, why] of [
      [["session", "explode"], /unknown command: session explode\nsee: hangar-cli help\n/],
      [["session", "set", "not-an-id", "--note", "x"], /SESSION_ID.*\nsee: hangar-cli help session set\n/],
      [["session", "set", ID], /nothing to change/],
      [["session", "set", ID, "--status", "later"], /todo\|doing\|done/],
      [["app", "set", "--open-at-login"], /needs a value/],
      [["app", "set", "--nope", "on"], /unknown option: --nope/],
      [["account", "set", "/a", "--name", "x", "--machine", "studio"], /this machine only/],
    ]) {
      const r = await a.cli(args);
      assert.deepEqual([r.code, r.out], [2, ""], args.join(" "));
      assert.match(r.err, why);
    }
  });

  test("what can't be undone isn't done without --yes: exit code 3, saying what it does", async () => {
    const asks = table.flatMap((c) => [
      ...(c.confirm ? [[c, c.args.filter((x) => x.required), c.confirm]] : []),
      ...c.args.filter((x) => x.confirm).map((x) => [c, c.args.filter((y) => y.required || y === x), x.confirm.why, x]),
    ]);
    assert.ok(asks.length >= 8);
    for (const [c, args, why, option] of asks) {
      const line = words(c, args);
      if (option?.confirm.value) line[line.indexOf(option.name) + 1] = option.confirm.value;
      const r = await a.cli(line);
      assert.deepEqual([r.code, r.out], [3, ""], line.join(" "));
      assert.ok(r.err.includes(why) && r.err.includes("--yes"), r.err);
    }
    // Every command that ends, removes or opens something up is among them.
    const named = new Set(asks.map(([c]) => c.command));
    for (const c of ["session close", "session transfer", "tab close-idle", "account remove", "account set", "herdr set", "machine remove", "machine sign-out", "machine recover", "remote set"]) {
      assert.ok(named.has(c), c);
    }
  });

  test("the pairing code goes on stdin: an argument is refused, and so is an empty stdin", async () => {
    const arg = await a.cli(["machine", "join", "123456"]);
    assert.equal(arg.code, 2);
    assert.match(arg.err, /unexpected/);
    for (const r of [await a.cli(["machine", "join"]), await a.flag(["--pair"])]) {
      assert.equal(r.code, 2);
      assert.match(r.err, /stdin/);
    }
    assert.equal((await a.flag(["--pair", "123456"])).code, 2);
  });

  // The skills send the reader to the help instead of listing commands; one they do name has to exist.
  test("every hangar-cli command the skills and docs name exists", () => {
    const files = execFileSync("git", ["ls-files", "-co", "--exclude-standard", "*.md"], { cwd: ROOT, encoding: "utf8" }).split("\n").filter(Boolean);
    const known = new Set(table.map((c) => c.command));
    let named = 0;
    for (const f of files) {
      for (const [, rest] of fs.readFileSync(path.join(ROOT, f), "utf8").matchAll(/hangar-cli(?:\.exe)? ([a-z][a-z-]*(?: [a-z][a-z-]*)?)[^`\n]*`/g)) {
        named++;
        if (!/^help\b/.test(rest)) assert.ok(known.has(rest), `${f}: hangar-cli ${rest}`);
      }
    }
    assert.ok(named > 0);
  });
});

// A stand-in for the app's executable, beside a copy of hangar-cli: what the command hands over, seen from outside.
// A script can't stand for an .exe, so on Windows the specs below cover the real thing only.
describe("what the command hands to the app", { skip: WIN32 && "needs a script as the app's executable" }, () => {
  let a, dir, cli;
  before(() => {
    a = makeApp();
    dir = path.join(a.w.root, "bin");
    fs.mkdirSync(dir);
    cli = path.join(dir, "hangar-cli");
    fs.copyFileSync(CLI, cli);
    fs.chmodSync(cli, 0o755);
  });
  after(() => a.stop());
  const standIn = (js) => {
    const app = path.join(dir, "Hangar");
    fs.writeFileSync(app, `#!${process.execPath}\nconst fs = require("fs"), file = process.argv[3];\n${js}\n`);
    fs.chmodSync(app, 0o755);
  };

  test("the request goes in a file only the person can read, never in the arguments, and the file goes away", async () => {
    standIn(`const seen = { argv: process.argv.slice(2), mode: (fs.statSync(file).mode & 0o777).toString(8), request: JSON.parse(fs.readFileSync(file, "utf8")) };
fs.appendFileSync(file, JSON.stringify({ ack: true }) + "\\n" + JSON.stringify({ out: seen }) + "\\n" + JSON.stringify({ exit: 0 }) + "\\n");`);
    const r = await a.exec(cli, ["machine", "join"], { input: "ABC-123\n" });
    assert.equal(r.code, 0, r.err);
    const seen = JSON.parse(r.out);
    assert.deepEqual(seen.request, { args: ["machine", "join"], stdin: "ABC-123" });
    assert.deepEqual([seen.argv.length, seen.argv[0], seen.mode], [2, "--reply", "600"]);
    assert.ok(!seen.argv.join(" ").includes("ABC-123"));
    assert.deepEqual(fs.readdirSync(a.tmp).filter((f) => f !== "hangar-cli.lock"), []);
  });

  test("answers are printed as they come, whole, errors on stderr, and the exit code is the app's", async () => {
    // A line cut in the middle of a character.
    standIn(`const line = Buffer.from(JSON.stringify({ out: { a: "ação" } }) + "\\n"), cut = line.indexOf(0xc3) + 1;
fs.appendFileSync(file, '{"ack":true}\\n'); fs.appendFileSync(file, line.subarray(0, cut));
setTimeout(() => { fs.appendFileSync(file, line.subarray(cut)); fs.appendFileSync(file, '{"err":"went wrong"}\\n{"exit":1}\\n'); }, 300);`);
    const r = await a.exec(cli, ["session", "list"]);
    assert.deepEqual([r.code, JSON.parse(r.out), r.err], [1, { a: "ação" }, "hangar: went wrong\n"]);
  });

  test("a link to hangar-cli, as one on the PATH, finds the app", async () => {
    standIn(`fs.appendFileSync(file, '{"ack":true}\\n{"out":1}\\n{"exit":0}\\n');`);
    const link = path.join(a.w.root, "hangar");
    fs.symlinkSync(cli, link);
    assert.equal((await a.exec(link, ["session", "list"])).out, "1\n");
  });

  test("without the app beside it, it says so", async () => {
    fs.rmSync(path.join(dir, "Hangar"));
    const r = await a.exec(cli, ["session", "list"]);
    assert.equal(r.code, 1);
    assert.match(r.err, /Hangar isn't in/);
  });
});

describe("the running app does what it is told", () => {
  let a, other, s, t;
  before(async () => {
    a = makeApp();
    other = addAccount(a.w, "claude-work");
    s = addSession(a.w, { cwd: "/w/acme/api", agentName: "Rate limiter", turns: [{ user: "add buckets" }] });
    t = addSession(a.w, { cwd: "/w/acme/web", agentName: "Login page", turns: [{ user: "fix the form" }] });
    await a.launch();
  });
  after(() => a.stop());

  test("sessions: listed, some fields only, status, note and order", async () => {
    const all = await a.ok("session", "list");
    assert.deepEqual(all.map((x) => x.title).sort(), ["Login page", "Rate limiter"]);
    assert.ok("cwd" in all[0]);
    const some = await a.ok("session", "list", "--fields", "id,title");
    assert.deepEqual(some.map((x) => Object.keys(x)), [["id", "title"], ["id", "title"]]);
    // Quotes, newlines and accents go through as they are.
    const note = `it's "there" — ação\nsecond line, 100% & <b> $HOME %PATH%`;
    assert.deepEqual(await a.ok("session", "set", s.id, "--status", "doing", "--note", note), { ok: true });
    const row = await a.session(s.id);
    assert.deepEqual([row.status, row.note], ["doing", note]);
    await a.ok("session", "set", s.id, "--note", "");
    assert.deepEqual([(await a.session(s.id)).note, (await a.session(s.id)).status], ["", "doing"]);
    await a.ok("session", "order", t.id, s.id);
    assert.ok((await a.session(t.id)).priority < (await a.session(s.id)).priority);
    await a.ok("session", "order", s.id, t.id);
    assert.ok((await a.session(s.id)).priority < (await a.session(t.id)).priority);
  });

  test("an unknown session is the app's error, exit code 1", async () => {
    const r = await a.cli(["session", "set", ID, "--note", "x"]);
    assert.deepEqual([r.code, r.out, r.err], [1, "", "hangar: unknown_session\n"]);
  });

  test("many commands at once are each answered", async () => {
    const got = await Promise.all(Array.from({ length: 8 }, (_, i) => i % 2 ? a.ok("session", "set", t.id, "--note", `n${i}`) : a.ok("session", "list", "--fields", "id")));
    got.forEach((g, i) => i % 2 ? assert.deepEqual(g, { ok: true }) : assert.equal(g.length, 2));
    assert.match((await a.session(t.id)).note, /^n\d$/);
    assert.deepEqual(fs.readdirSync(a.tmp).filter((f) => f.startsWith("hangar-reply-")), [], "no request left behind");
  });

  test("session resume opens the session in the terminal", async () => {
    assert.deepEqual(await a.ok("session", "resume", s.id), { opened: true });
    await waitFor(() => resumed(a.w, s.id));
    const places = await a.ok("session", "places", s.id);
    assert.deepEqual(places, { app: false, window: false, spaces: [] });
    const bad = await a.cli(["session", "resume", s.id, "--opener", "nope"]);
    assert.deepEqual([bad.code, bad.err], [1, "hangar: unknown_opener\n"]);
  });

  test("session close ends an open session once the person agreed, and only then", async () => {
    const live = addSession(a.w, { cwd: "/w/acme/live", turns: [{ user: "go" }] });
    const child = addLive(a.w, live, undefined, { console: true });
    await waitFor(async () => (await a.session(live.id))?.live);
    assert.equal((await a.cli(["session", "close", live.id])).code, 3);
    assert.ok((await a.session(live.id)).live, "still open");
    assert.deepEqual(await a.ok("session", "close", live.id, "--yes"), { closed: true });
    await waitFor(async () => !(await a.session(live.id)).live);
    assert.deepEqual(await a.ok("session", "close", live.id, "--yes"), { closed: false, reason: "not_running" });
    child.kill();
  });

  test("session transfer copies a session to another account, and with --remove moves it", async () => {
    const m = addSession(a.w, { cwd: "/w/acme/move", turns: [{ user: "move me" }] });
    await a.ok("session", "list");
    assert.deepEqual(await a.ok("session", "transfer", m.id, "--to", other), { account: other, removed: false });
    assert.ok(fs.existsSync(m.file));
    assert.equal((await a.session(m.id)).account, other);
    const n = addSession(a.w, { cwd: "/w/acme/move", turns: [{ user: "me too" }] });
    await a.ok("session", "list");
    assert.equal((await a.cli(["session", "transfer", n.id, "--to", other, "--remove"])).code, 3);
    assert.ok(fs.existsSync(n.file));
    assert.deepEqual(await a.ok("session", "transfer", n.id, "--to", other, "--remove", "--yes"), { account: other, removed: true });
    assert.ok(!fs.existsSync(n.file));
  });

  test("done detection runs when asked; its suggestion is accepted or dismissed", async () => {
    const done = (x) => addSession(a.w, { cwd: "/w/acme/done", turns: [{ user: x }, { assistant: "done" }, { user: "great, thanks" }] });
    const [yes, no] = [done("finish alpha"), done("finish beta")];
    const v = { done: true, confidence: 0.6, evidence: "great, thanks", reason: "finished" };
    setVerdicts(a.w, [{ match: "finish alpha", verdict: v }, { match: "finish beta", verdict: v }]);
    assert.equal((await a.ok("detection", "status")).lastEnd, null);
    assert.deepEqual(await a.ok("detection", "run"), { started: true });
    await waitFor(async () => (await a.ok("detection", "status")).lastEnd, { timeout: 30000 });
    assert.ok((await a.session(yes.id)).suggestion && (await a.session(no.id)).suggestion);
    await a.ok("suggestion", "accept", yes.id);
    await a.ok("suggestion", "dismiss", no.id);
    const [y, n] = [await a.session(yes.id), await a.session(no.id)];
    assert.deepEqual([y.status, y.doneBy, n.status, n.suggestion], ["done", "suggestion", "todo", null]);
    await a.ok("detection", "set", "--account", a.w.claude);
    assert.equal((await a.ok("detection", "status")).account, a.w.claude);
    await a.ok("detection", "set", "--account", "own");
    assert.equal((await a.ok("detection", "status")).account, "own");
  });

  test("accounts: added, changed, hidden and removed", async () => {
    const extra = addAccount(a.w, "extra", { scanned: false });
    const get = async () => (await a.ok("account", "list")).find((x) => x.dir === extra);
    assert.equal(await get(), undefined);
    assert.deepEqual(await a.ok("account", "add", extra), { dir: extra });
    await a.ok("account", "set", extra, "--name", "Side work", "--color", "#112233", "--hidden", "on");
    assert.deepEqual((({ name, color, hidden }) => ({ name, color, hidden }))(await get()), { name: "Side work", color: "#112233", hidden: true });
    await a.ok("account", "set", extra, "--cleanup-days", "90", "--hidden", "off", "--yes");
    assert.deepEqual([(await get()).cleanupDays, (await get()).hidden], [90, false]);
    await a.ok("account", "set", extra, "--cleanup-days", "default", "--yes");
    assert.equal((await get()).cleanupSet, false);
    await a.ok("account", "set", extra, "--session-start-hook", "on");
    assert.equal((await get()).sessionStartHook, true);
    await a.ok("account", "set", extra, "--session-start-hook", "off");
    assert.equal((await a.cli(["account", "remove", extra])).code, 3);
    assert.deepEqual(await a.ok("account", "remove", extra, "--yes"), { removed: true });
    assert.equal(await get(), undefined);
    assert.ok(fs.existsSync(extra), "its files stay");
  });

  test("openers, insights, idle tabs and the machine", async () => {
    const o = await a.ok("opener", "list");
    const shell = Object.keys(o.shells)[0];
    await a.ok("opener", "set", "--shell", shell);
    assert.equal((await a.ok("opener", "list")).preferred.shell, shell);
    await a.ok("opener", "set", "--shell", "");
    assert.ok(!(await a.ok("opener", "list")).preferred.shell);
    assert.equal(typeof (await a.ok("insights", "show")), "object");
    if (DARWIN) setTabs(a.w, [{ tty: "ttys901", busy: false }, { tty: "ttys902", busy: true }]);
    assert.deepEqual(await a.ok("tab", "close-idle", "--yes"), { closed: DARWIN ? 1 : 0 });
    setTabs(a.w, []);
    assert.equal((await a.ok("machine", "info")).os, DARWIN ? "macos" : "windows");
  });

  test("herdr: its settings, and restoring what its terminals lost, by command and by the app's flag", async () => {
    const lost = () => fs.writeFileSync(a.hc, JSON.stringify([{ address: "t1", pid: 4242, fg: 4242, fgName: WIN32 ? "pwsh.exe" : "zsh", labels: { "hangar.session": s.id, "hangar.pid": "1" } }]));
    await a.ok("herdr", "set", "--auto", "off");
    lost();
    const st = await a.ok("herdr", "status");
    assert.deepEqual([st.enabled, st.auto, st.restorable], [true, false, [{ terminal: "t1", session: s.id }]]);
    assert.deepEqual(await a.ok("herdr", "restore"), { restored: [{ terminal: "t1", session: s.id }], failed: [] });
    assert.equal(calls(a.w, "hc").filter((c) => c.args[0] === "send").length, 1);
    lost();
    const flag = await a.flag(["--restore"]);
    assert.deepEqual([flag.code, flag.out], [0, `restored: t1 ${s.id}\n`]);
    // One that couldn't be: said, and in the exit code.
    const broken = () => fs.writeFileSync(a.hc, JSON.stringify([{ address: "t1", pid: 4242, fg: 4242, fgName: "fish", labels: { "hangar.session": s.id, "hangar.pid": "1" } }]));
    broken();
    const r = await a.cli(["herdr", "restore"]);
    assert.equal(r.code, 1);
    assert.equal(JSON.parse(r.out).failed[0].terminal, "t1");
    broken();
    const plain = await a.flag(["--restore"]);
    assert.deepEqual([plain.code, plain.out.startsWith(`failed: t1 ${s.id} (`)], [1, true], plain.out);
    assert.equal((await a.cli(["herdr", "set", "--enabled", "off"])).code, 3);
    await a.ok("herdr", "set", "--enabled", "off", "--yes");
    assert.equal((await a.ok("herdr", "status")).enabled, false);
    const off = await a.cli(["herdr", "restore"]);
    assert.deepEqual([off.code, off.err], [1, "hangar: herdr_off\n"]);
    await a.ok("herdr", "set", "--enabled", "on");
    fs.writeFileSync(a.hc, "[]");
  });

  test("remote control turns on only once the person agreed; signed out, there are no machines", async () => {
    assert.equal((await a.cli(["remote", "set", "--enabled", "on"])).code, 3);
    assert.equal((await a.ok("remote", "status")).enabled, false);
    await a.ok("remote", "set", "--enabled", "on", "--yes");
    assert.equal((await a.ok("remote", "status")).enabled, true);
    await a.ok("remote", "set", "--enabled", "off");
    assert.equal((await a.ok("remote", "status")).enabled, false);
    assert.deepEqual(await a.ok("machine", "list"), { link: { state: "off" } });
    for (const args of [["session", "list", "--machine", "studio"], ["machine", "offer"], ["machine", "sign-in"]]) {
      const r = await a.cli(args);
      assert.deepEqual([r.code, r.err], [1, "hangar: cloud_off\n"], args.join(" "));
    }
  });

  test("the app's settings", async () => {
    await a.ok("app", "set", "--open-at-login", "on", "--login-start", "minimized", "--close-to-tray", "off", "--minimize-to-tray", "on");
    const { tray, ...set } = await a.ok("app", "settings");
    assert.deepEqual(set, { openAtLogin: true, loginStart: "minimized", closeToTray: false, minimizeToTray: true });
    assert.equal(tray, WIN32);
    await a.ok("app", "set", "--open-at-login", "off", "--login-start", "tray", "--close-to-tray", "on", "--minimize-to-tray", "off");
    assert.deepEqual((({ tray, ...o }) => o)(await a.ok("app", "settings")), { openAtLogin: false, loginStart: "tray", closeToTray: true, minimizeToTray: false });
  });

  test("the window: hidden, shown, minimized, on a page, reloaded and in another language", async () => {
    const until = (want) => waitFor(async () => {
      const st = await a.ok("app", "status");
      return Object.entries(want).every(([k, v]) => st[k] === v);
    }).catch(async () => assert.fail(`wanted ${JSON.stringify(want)}: ${JSON.stringify(await a.ok("app", "status"))}`));
    assert.equal((await a.ok("app", "status")).version, require("../package.json").version);
    await a.ok("app", "hide");
    await until({ visible: false });
    assert.equal((await a.ok("session", "list", "--fields", "id")).length > 0, true, "it keeps running");
    await a.ok("app", "show");
    await until({ visible: true, minimized: false });
    if (!locked()) {
      await a.ok("app", "minimize");
      await until({ minimized: true });
      await a.ok("app", "show");
      await until({ visible: true, minimized: false });
    }
    for (const view of ["done", "insights", "pending", "settings"]) {
      await a.ok("app", "hide");
      await a.ok("app", "view", view);
      await until({ view, visible: true });
    }
    // Settings aren't a page it starts on: back from them, it has reloaded.
    await a.ok("app", "reload");
    await until({ view: "pending" });
    for (const language of ["pt", "en"]) {
      await a.ok("app", "language", language);
      await until({ language });
    }
  });

  // The whole table, so a command added later is here too: the app knows it and answers it.
  test("every command gets an answer", async () => {
    const table = await a.ok("help", "--json");
    // Their own specs: these end the app or wait for another machine.
    const apart = ["app quit", "machine offer", "machine join"];
    for (const c of table.filter((c) => !apart.includes(c.command))) {
      const r = await a.cli([...words(c), "--yes"]);
      assert.ok(r.code === 0 || r.code === 1, `${c.command}: ${r.code} ${r.err}`);
      if (r.code === 0) JSON.parse(r.out);
      else assert.match(r.err, /^hangar: /, c.command);
      assert.doesNotMatch(r.err, /has no command|doesn't know|no answer|didn't load|invalid_json|not found/, c.command);
    }
  });

  test("app quit answers, then quits", async () => {
    assert.deepEqual(await a.ok("app", "quit"), { ok: true });
    assert.equal(await a.exited, 0);
  });
});

describe("with Hangar closed", () => {
  let a;
  before(() => { a = makeApp(); });
  after(() => a.stop());

  test("a command starts it without its window, and the next ones go to the same one", async () => {
    const s = addSession(a.w, { agentName: "Cold start", turns: [{ user: "hi" }] });
    a.up = true;
    // Several at once: one starts the app, the others go to it. A second app would stay behind. Each one's output ends
    // with it (exec waits for that), not with the app it started.
    const all = await Promise.all(Array.from({ length: 4 }, () => a.ok("session", "list")));
    assert.deepEqual(all.map((l) => l.map((x) => x.id)), Array(4).fill([s.id]));
    const list = WIN32 ? execFileSync("powershell.exe", ["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='hangar.exe'\" | ForEach-Object CommandLine"], { encoding: "utf8" })
      : execFileSync("ps", ["-axwwo", "command"], { encoding: "utf8" });
    assert.equal(list.split(/\r?\n/).filter((l) => l.includes("--reply") && l.includes(path.basename(a.w.root))).length, 1, list);
    assert.equal((await a.ok("app", "status")).visible, false);
    // A page set by one command is there for the next: it outlived the command that started it.
    await a.ok("app", "view", "settings");
    const st = await a.ok("app", "status");
    assert.deepEqual([st.view, st.visible], ["settings", true]);
  });
});
