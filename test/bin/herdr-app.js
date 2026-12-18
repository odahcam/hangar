#!/usr/bin/env node
// Fake herdr-app: logs its arguments (see log.js); `ls` answers the spaces in FAKE_HERDR_SPACES (none without it).
// While the file FAKE_HERDR_CLOSED names exists the window is closed: every command fails as herdr-app's does, and
// herdr-app with no arguments opens the window (takes the file away). `do` answers ok, also to agent.focus for a
// terminal without a pane, as the real one does while showing nothing; FAKE_HERDR_REFUSES names a command that fails.
require("./log.js");
const fs = require("node:fs");
const closed = process.env.FAKE_HERDR_CLOSED;
if (closed && fs.existsSync(closed)) {
  if (process.argv.length <= 2) { fs.rmSync(closed); process.exit(0); }
  process.stderr.write(`herdr-app: no Herdr window at ${closed}.sock: No such file or directory (os error 2)\n`);
  process.exit(2);
}
if (process.argv[2] === "do" && process.argv[3] === process.env.FAKE_HERDR_REFUSES) {
  process.stdout.write(JSON.stringify({ error: `no running terminal "${process.argv[5]}"` }));
  process.exit(1);
}
if (process.argv[2] === "ls") {
  const f = process.env.FAKE_HERDR_SPACES;
  process.stdout.write(f && fs.existsSync(f) ? fs.readFileSync(f, "utf8") : JSON.stringify({ spaces: [] }));
}
