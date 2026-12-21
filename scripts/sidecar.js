// Builds the programs that ship beside the app, the resume helper and the command line (core/src/bin/hangar-resume.rs,
// hangar-cli.rs), and puts them where the app bundle takes them from: app/binaries/<name>-<target triple>, Tauri's
// externalBin (see app/tauri.conf.json), which lands beside the app's executable (Hangar.app/Contents/MacOS, the
// install folder on Windows).
//   node scripts/sidecar.js [debug|release]
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const BINS = ["hangar-resume", "hangar-cli"];
const profile = process.argv[2] === "release" ? "release" : "debug";
const root = path.join(__dirname, "..");
const exe = process.platform === "win32" ? ".exe" : "";
execFileSync("cargo", ["build", "-q", "-p", "hangar-core", ...BINS.flatMap((b) => ["--bin", b]), ...(profile === "release" ? ["--release"] : [])],
  { cwd: root, stdio: "inherit" });
const triple = execFileSync("rustc", ["-vV"], { encoding: "utf8" }).match(/^host: (\S+)$/m)[1];
fs.mkdirSync(path.join(root, "app", "binaries"), { recursive: true });
for (const b of BINS) fs.copyFileSync(path.join(root, "target", profile, b + exe), path.join(root, "app", "binaries", `${b}-${triple}${exe}`));
