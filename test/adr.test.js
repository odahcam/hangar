// docs/adr: one number per ADR, the same in the file's name and its title (docs/adr/README.md).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const DIR = path.join(__dirname, "../docs/adr");

// What's wrong with these ADRs ({ file name: text }), a line each.
function problems(adrs) {
  const seen = new Map(), out = [];
  for (const [file, text] of Object.entries(adrs)) {
    const n = file.match(/^(\d{4})-[a-z0-9-]+\.md$/)?.[1];
    if (!n) { out.push(`${file}: not NNNN-subject.md`); continue; }
    if (!text.startsWith(`# ${n}: `)) out.push(`${file}: its title doesn't start with "# ${n}: "`);
    if (seen.has(n)) out.push(`${file}: ${n} is ${seen.get(n)}'s`);
    else seen.set(n, file);
  }
  return out;
}

test("each ADR has a number of its own, the same in its name and its title", () => {
  const files = fs.readdirSync(DIR).filter((f) => f !== "README.md").sort();
  assert.ok(files.length);
  assert.deepEqual(problems(Object.fromEntries(files.map((f) => [f, fs.readFileSync(path.join(DIR, f), "utf8")]))), []);
});

test("a repeated number, another title's number and a name without one are told", () => {
  assert.deepEqual(problems({ "0001-a.md": "# 0001: A\n", "0003-b.md": "# 0003: B\n" }), [], "a gap is fine");
  assert.deepEqual(problems({ "0001-a.md": "# 0001: A\n", "0001-b.md": "# 0001: B\n" }), ["0001-b.md: 0001 is 0001-a.md's"]);
  assert.deepEqual(problems({ "0002-a.md": "# 2. A\n" }), ['0002-a.md: its title doesn\'t start with "# 0002: "']);
  assert.deepEqual(problems({ "notes.md": "# Notes\n" }), ["notes.md: not NNNN-subject.md"]);
});
