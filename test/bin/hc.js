#!/usr/bin/env node
// Fake hc (herdr-core): terminals come from the JSON file FAKE_HC ([{ address, pid, fg, fgName, labels }]); label
// writes back to it; every call is logged, with whether it carried a terminal's identity (HC_TERMINAL_ID).
const fs = require("node:fs");
const [cmd, addr, ...rest] = process.argv.slice(2);
const terms = JSON.parse(fs.readFileSync(process.env.FAKE_HC, "utf8"));
fs.appendFileSync(process.env.FAKE_LOG, JSON.stringify({ bin: "hc", args: process.argv.slice(2), identity: "HC_TERMINAL_ID" in process.env }) + "\n");
// Written whole: the test reads these files while this runs, and one rewritten in place can be read half empty. Windows
// refuses the rename while someone has the file open, so it is tried again for a while.
const save = (file, value) => {
  const tmp = `${file}.${process.pid}`;
  fs.writeFileSync(tmp, JSON.stringify(value));
  for (let tries = 100; ; tries--) {
    try { return fs.renameSync(tmp, file); } catch (e) {
      if (!tries || !["EPERM", "EACCES", "EBUSY"].includes(e.code)) throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
  }
};
const t = terms.find((t) => t.address === addr);
const view = (t) => ({ address: t.address, pid: t.pid, state: "live", labels: t.labels, foreground: { pid: t.fg, name: t.fgName ?? "zsh", argv: t.fgArgv ?? [t.fgName ?? "zsh"] } });
if (cmd === "run") process.stdout.write(JSON.stringify({ address: "t9" }));
else if (cmd === "ls") process.stdout.write(JSON.stringify({ terminals: terms.map((t) => ({ address: t.address, cwd: t.cwd })) }));
else if (!t) { process.stderr.write("not_found"); process.exit(3); }
else if (cmd === "get") process.stdout.write(JSON.stringify(view(t)));
else if (cmd === "label") {
  for (const kv of rest) {
    const [k, v] = kv.split(/=(.*)/s);
    if (v) t.labels[k] = v; else delete t.labels[k];
  }
  // busyOnLabel: the person opens a program in the shell (its pid here) while Hangar is still getting the line ready.
  if (t.busyOnLabel) t.fg = t.busyOnLabel;
  save(process.env.FAKE_HC, terms);
} else if (cmd === "send") {
  // What runs once the line is submitted: the resume helper, unless sendLandsIn ({ pid, argv }) says the person had
  // opened another program meanwhile (hc send holds the line while they type, then submits it to whatever runs).
  // The line's words after the cd: "&& " for a POSIX shell, "; & " for PowerShell (the helper's path, the session id,
  // --config). By default the helper became the session's claude.
  const words = [...(rest[0]?.split(/&& |; & /)[1] ?? "").matchAll(/'([^']*)'/g)].map((m) => m[1]);
  const to = t.sendLandsIn === "helper" ? { pid: 7777, argv: words } : t.sendLandsIn ?? { pid: 7777, argv: ["claude", "--resume", words[1]] };
  Object.assign(t, { fg: to.pid, fgName: to.argv[0].split(/[\\/]/).pop(), fgArgv: to.argv });
  // sessionsDir: the session starts as a claude of the terminal's own pid (Claude Code's sessions/<pid>.json), as on
  // Windows, where hc reports the shell in front even while claude runs.
  // sendTrigger: a file the terminal's stand-in waits for, to start the helper (with the line's words) under itself.
  if (t.sendTrigger) save(t.sendTrigger, words);
  if (t.sessionsDir) save(require("node:path").join(t.sessionsDir, `${t.pid}.json`), { pid: t.pid, sessionId: words[1] });
  save(process.env.FAKE_HC, terms);
} else process.exit(2);
