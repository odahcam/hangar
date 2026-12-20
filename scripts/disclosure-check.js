#!/usr/bin/env node
// Disclosure check: this repository is public, and a security analysis (an open problem, how it is reached, what is
// left to fix) never goes into it; analyses live in a private draft security advisory on GitHub (CLAUDE.md). Run by the
// pre-push hook (.githooks/pre-push) and by CI on every push and PR.
//
//   node scripts/disclosure-check.js [--ref <name>]... [--text <file>]... [<commit>...]
//
// Each commit is checked by its message, the lines it adds and the names of the files it adds; --ref checks a branch
// name, --text a file's text (a PR's title and body). A commit whose message carries the trailer
// `Security-disclosure: fixed` is passed: the person confirmed it names only what is already fixed. Exit 1 on a match.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");

// Words of a security analysis, in English and Portuguese. Matched case-insensitively against whole words or phrases.
const TERMS = [
  /vulnerab/i, /\bexploit/i, /\battackers?\b/i, /\batacantes?\b/i, /\bweakness(es)?\b/i, /\bfraquezas?\b/i,
  /\bachados?\b/i, /\bbrechas?\b/i, /\bred[ _-]?team/i, /\bpen(etration )?test/i, /\bproof[ -]of[ -]concept\b/i,
  /\bPoC\b/, /\bCVE-\d/i, /\bthreat model/i, /\bsecurity (review|finding|flaw|hole|issue|bug)s?\b/i,
  /\bfalhas? de seguran[cç]a/i, /\ban[aá]lises? de seguran[cç]a/i, /\b(still|remains?) exploitable\b/i,
];
// Names of files that hold an analysis.
const NAMES = /(^|\/)[^/]*(vuln|advisor|pentest|red[-_]?team|threat|findings?)[^/]*$/i;
// The check names the terms itself.
const OWN = new Set(["scripts/disclosure-check.js", "test/disclosure-check.test.js"]);
const TRAILER = /^Security-disclosure: fixed$/m;

const git = (...args) => execFileSync("git", args, { encoding: "utf8", maxBuffer: 256 << 20 });
const term = (text) => TERMS.find((t) => t.test(text));

function checkText(where, text) {
  return text.split("\n").flatMap((line, i) => (term(line) ? [`${where}:${i + 1}: ${line.trim().slice(0, 120)}`] : []));
}

function checkCommit(c) {
  const short = c.slice(0, 7);
  const message = git("show", "-s", "--format=%B", c);
  if (TRAILER.test(message)) return [];
  const out = checkText(`${short} message`, message);
  for (const name of git("show", "--format=", "--name-only", "--diff-filter=A", c).split("\n").filter(Boolean)) {
    if (!OWN.has(name) && NAMES.test(name)) out.push(`${short} ${name}: a file named like an analysis`);
  }
  // Added lines only, per file: what was there before is checked when it went in.
  let file = null, line = 0;
  for (const l of git("show", "--format=", "--unified=0", "--no-color", "--no-ext-diff", c).split("\n")) {
    if (l.startsWith("+++ ")) file = l.slice(4).replace(/^b\//, "");
    else if (l.startsWith("@@")) line = Number(l.match(/\+(\d+)/)?.[1] ?? 0);
    else if (l.startsWith("+") && file && !OWN.has(file)) {
      if (term(l)) out.push(`${short} ${file}:${line}: ${l.slice(1).trim().slice(0, 120)}`);
      line++;
    }
  }
  return out;
}

function main(argv) {
  const found = [];
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--ref") found.push(...checkText("branch", argv[++i] ?? ""));
    else if (argv[i] === "--text") found.push(...checkText(argv[i + 1], fs.readFileSync(argv[++i], "utf8")));
    else found.push(...checkCommit(argv[i]));
  }
  if (found.length) {
    process.stderr.write(
      "disclosure check: this public repository would get what reads as a security analysis:\n" +
        found.map((f) => `  ${f}\n`).join("") +
        "Analyses go in a private draft security advisory on GitHub (CLAUDE.md), not here. If it names only what is\n" +
        "already fixed, and the user said so for this commit, add the trailer `Security-disclosure: fixed`.\n",
    );
    return 1;
  }
  return 0;
}

if (require.main === module) process.exit(main(process.argv.slice(2)));
module.exports = { TERMS, NAMES, main };
