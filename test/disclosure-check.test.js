// The disclosure check (scripts/disclosure-check.js) and the pre-push hook that runs it, on throwaway git repositories.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { spawnSync, execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const ROOT = path.join(__dirname, "..");
const SCRIPT = path.join(ROOT, "scripts", "disclosure-check.js");

function repo() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "disclosure-"));
  const git = (...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null" } }).trim();
  git("init", "-q", "-b", "main");
  git("config", "user.email", "tester");
  git("config", "user.name", "Test");
  git("config", "core.hooksPath", "/dev/null");
  // A commit of `files` ({ name: text }) with `message`; its id.
  const commit = (files, message) => {
    for (const [name, text] of Object.entries(files)) {
      fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
      fs.writeFileSync(path.join(dir, name), text);
      git("add", name);
    }
    git("commit", "-q", "--allow-empty", "-m", message);
    return git("rev-parse", "HEAD");
  };
  commit({ "README.md": "# Thing\n" }, "First");
  return { dir, git, commit, done: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

const check = (dir, ...args) => spawnSync(process.execPath, [SCRIPT, ...args], { cwd: dir, encoding: "utf8" });

test("a commit with no security analysis passes", () => {
  const r = repo();
  try {
    const c = r.commit({ "src/a.js": "// Finds the session's folder.\nconst x = 1;\n" }, "Folder lookup: the session's own");
    const out = check(r.dir, c);
    assert.equal(out.status, 0, out.stderr);
  } finally { r.done(); }
});

test("added lines, a message or a file name that read as a security analysis are stopped, each said", () => {
  const r = repo();
  try {
    const line = r.commit({ "src/a.js": "const x = 1;\n// An attacker in the same folder could swap it.\n" }, "Tidy");
    let out = check(r.dir, line);
    assert.equal(out.status, 1);
    assert.match(out.stderr, /src\/a\.js:2: \/\/ An attacker in the same folder/);
    for (const message of ["Fix the red team's finding", "Pre-flight: the race is still exploitable", "Corrige a fraqueza do restore"]) {
      out = check(r.dir, r.commit({}, message));
      assert.equal(out.status, 1, message);
      assert.match(out.stderr, / message:1: /, message);
    }
    out = check(r.dir, r.commit({ "docs/vuln-notes.md": "Notes.\n" }, "Notes"));
    assert.equal(out.status, 1);
    assert.match(out.stderr, /docs\/vuln-notes\.md: a file named like an analysis/);
  } finally { r.done(); }
});

test("only added lines count: a commit removing an analysis passes", () => {
  const r = repo();
  r.commit({ "docs/a.md": "Intro.\nThe weakness that is left.\n" }, "Docs\n\nSecurity-disclosure: fixed");
  try {
    const out = check(r.dir, r.commit({ "docs/a.md": "Intro.\n" }, "Docs: only what is done"));
    assert.equal(out.status, 0, out.stderr);
  } finally { r.done(); }
});

test("the trailer passes a commit the person confirmed names only what is fixed", () => {
  const r = repo();
  try {
    const c = r.commit({ "docs/adr/0009.md": "What went wrong: a weakness in the quoting, fixed here.\n" }, "ADR 9\n\nSecurity-disclosure: fixed");
    assert.equal(check(r.dir, c).status, 0);
    const wrong = r.commit({ "docs/b.md": "A weakness.\n" }, "B\n\nSecurity-disclosure: maybe");
    assert.equal(check(r.dir, wrong).status, 1);
  } finally { r.done(); }
});

test("branch names and a PR's text are checked; the check's own files aren't", () => {
  const r = repo();
  try {
    assert.equal(check(r.dir, "--ref", "fix/red-team-findings").status, 1);
    assert.equal(check(r.dir, "--ref", "fix/typed-script").status, 0);
    const body = path.join(r.dir, "pr.txt");
    fs.writeFileSync(body, "Title\n\nCloses the vulnerability in the restore.\n");
    assert.equal(check(r.dir, "--text", body).status, 1);
    fs.writeFileSync(body, "Title\n\nThe restore checks what the line reached.\n");
    assert.equal(check(r.dir, "--text", body).status, 0);
    const own = r.commit({ "scripts/disclosure-check.js": "// vulnerab, exploit, attacker\n", "test/disclosure-check.test.js": "// weakness\n" }, "The check");
    assert.equal(check(r.dir, own).status, 0);
  } finally { r.done(); }
});

test("a merge's own message is checked, not the changes it brings", () => {
  const r = repo();
  try {
    r.git("checkout", "-q", "-b", "side");
    r.commit({ "docs/a.md": "A weakness.\n" }, "Side\n\nSecurity-disclosure: fixed");
    r.git("checkout", "-q", "main");
    r.commit({ "b.md": "B\n" }, "B");
    r.git("merge", "-q", "--no-ff", "side", "-m", "Merge side");
    assert.equal(check(r.dir, r.git("rev-parse", "HEAD")).status, 0, "the trailer's commit passed, the merge brings it");
    r.git("reset", "-q", "--hard", "HEAD~1");
    r.git("merge", "-q", "--no-ff", "side", "-m", "Merge the red team's notes");
    assert.equal(check(r.dir, r.git("rev-parse", "HEAD")).status, 1);
  } finally { r.done(); }
});

// The hook against real pushes, to a bare repository standing for GitHub. Installed as `npm install` does, in the
// repository's own hooks folder: it holds in every worktree, whatever branch is checked out, and a checkout can't
// change it.
const hookTest = { skip: process.platform === "win32" && "the hook runs under Git for Windows' sh, exercised on macOS" };
const { install } = require("../scripts/install-hooks");

test("the installed pre-push hook stops a push with an analysis and lets a clean one through, in any worktree", hookTest, () => {
  const r = repo();
  const remote = fs.mkdtempSync(path.join(os.tmpdir(), "disclosure-remote-"));
  const tree = fs.mkdtempSync(path.join(os.tmpdir(), "disclosure-tree-"));
  try {
    execFileSync("git", ["init", "-q", "--bare", remote]);
    r.git("config", "--unset", "core.hooksPath");
    assert.match(install(r.dir), /installed in/);
    r.git("remote", "add", "origin", remote);
    const push = (cwd, ref) => spawnSync("git", ["push", "-q", "origin", ref], { cwd, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null" } });
    assert.equal(push(r.dir, "main").status, 0);
    r.commit({ "src/a.js": "// Still exploitable from a draft.\n" }, "Restore");
    let out = push(r.dir, "main");
    assert.notEqual(out.status, 0);
    assert.match(out.stderr, /disclosure check/);
    assert.equal(execFileSync("git", ["--git-dir", remote, "log", "--format=%s", "-1", "main"], { encoding: "utf8" }).trim(), "First");
    r.git("reset", "-q", "--hard", "HEAD~1");
    r.commit({ "src/a.js": "// Checks what the line reached.\n" }, "Restore");
    assert.equal(push(r.dir, "main").status, 0);
    r.git("checkout", "-q", "-b", "fix/red-team-notes");
    assert.notEqual(push(r.dir, "fix/red-team-notes").status, 0, "the branch's name");
    // A worktree of a branch with nothing of the check in it, and with a hooks folder of its own: the hook still runs.
    r.git("checkout", "-q", "main");
    fs.rmSync(tree, { recursive: true });
    r.git("worktree", "add", "-q", "-b", "other", tree, "main");
    fs.mkdirSync(path.join(tree, ".githooks"));
    fs.writeFileSync(path.join(tree, ".githooks", "pre-push"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
    execFileSync("git", ["-C", tree, "commit", "-q", "--allow-empty", "-m", "A password prompt gets the line"], { env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null" } });
    out = push(tree, "other");
    assert.notEqual(out.status, 0, "pushed from the worktree");
    assert.match(out.stderr, /message:1: A password prompt gets the line/);
  } finally { r.done(); fs.rmSync(remote, { recursive: true, force: true }); fs.rmSync(tree, { recursive: true, force: true }); }
});

test("another pre-push hook is left alone, and an earlier core.hooksPath on .githooks is taken away", hookTest, () => {
  const r = repo();
  try {
    r.git("config", "core.hooksPath", ".githooks");
    const theirs = path.join(r.dir, ".git", "hooks", "pre-push");
    fs.writeFileSync(theirs, "#!/bin/sh\n# someone's own\n", { mode: 0o755 });
    assert.match(install(r.dir), /another pre-push hook/);
    assert.equal(fs.readFileSync(theirs, "utf8"), "#!/bin/sh\n# someone's own\n");
    assert.equal(spawnSync("git", ["config", "--get", "core.hooksPath"], { cwd: r.dir }).status, 1, "core.hooksPath unset");
    fs.rmSync(theirs);
    assert.match(install(r.dir), /installed in/);
    assert.match(install(r.dir), /installed in/, "installing again replaces its own hook");
  } finally { r.done(); }
});
