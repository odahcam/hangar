#!/usr/bin/env node
// Installs the disclosure check's pre-push hook (scripts/pre-push, with scripts/disclosure-check.js beside it) in the
// repository's own hooks folder, shared by all its worktrees and untouched by checkouts. Not core.hooksPath on a
// versioned folder: git would then run whatever hooks the checked-out branch brings. Run by `npm install` (prepare).
// A pre-push hook that isn't this one is left alone, and said.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const MARK = "# hangar disclosure check";
const ROOT = path.join(__dirname, "..");

function install(cwd = ROOT) {
  let common;
  try {
    common = path.resolve(cwd, execFileSync("git", ["rev-parse", "--git-common-dir"], { cwd, encoding: "utf8" }).trim());
  } catch {
    return "not a git repository: nothing installed";
  }
  // An earlier version pointed core.hooksPath at a versioned folder.
  try {
    if (execFileSync("git", ["config", "--get", "core.hooksPath"], { cwd, encoding: "utf8" }).trim() === ".githooks") {
      execFileSync("git", ["config", "--unset", "core.hooksPath"], { cwd });
    }
  } catch {}
  const hooks = path.join(common, "hooks");
  const hook = path.join(hooks, "pre-push");
  if (fs.existsSync(hook) && !fs.readFileSync(hook, "utf8").includes(MARK)) {
    return `${hook} is another pre-push hook: left alone, the disclosure check isn't installed`;
  }
  fs.mkdirSync(hooks, { recursive: true });
  fs.copyFileSync(path.join(ROOT, "scripts", "disclosure-check.js"), path.join(hooks, "disclosure-check.js"));
  fs.copyFileSync(path.join(ROOT, "scripts", "pre-push"), hook);
  fs.chmodSync(hook, 0o755);
  return `disclosure check installed in ${hooks}`;
}

if (require.main === module) console.log(install());
module.exports = { install };
