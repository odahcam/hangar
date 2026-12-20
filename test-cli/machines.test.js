// hangar-cli between machines: three desktop apps with identities of their own, signed in to one account over a local
// relay (test/relay.js), paired from the command line, and one driven from another with --machine.
const { test, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { addLive, addSession } = require("../test/helpers");
const { noRelay: skip, startRelay } = require("../test/relay");
const { makeApp, waitFor } = require("./app");

let relay;
const apps = [];
before(async () => { if (!skip) relay = await startRelay(); });
after(async () => {
  for (const a of apps) await a.stop();
  relay?.stop();
});

async function machine() {
  const a = makeApp();
  apps.push(a);
  a.env = relay.env(fs.mkdtempSync(path.join(a.w.root, "secrets-")));
  await a.launch();
  assert.equal((await a.ok("machine", "list")).link.state, "signed_out");
  const { url } = await a.ok("machine", "sign-in");
  // The browser brings the link back by starting the app with it.
  await a.flag([relay.callback(url)]);
  return a;
}
const until = (a, pred, what) => waitFor(async () => { const s = await a.ok("machine", "list"); return pred(s) && s; }, { timeout: 30000, every: 300 })
  .catch(async () => { throw new Error(`timed out waiting for ${what}: ${JSON.stringify(await a.ok("machine", "list"))}`); });

test("machines pair from the command line, and one drives another", { skip, timeout: 240000 }, async () => {
  const a = await machine();
  const me = await until(a, (s) => s.trust?.state === "member", "the first machine to root the account");
  assert.deepEqual(me.machines.map((m) => [m.me, m.online, typeof m.name]), [[true, true, "string"]]);

  const b = await machine();
  await until(b, (s) => s.trust?.state === "not_paired", "the second to see an account it isn't in");
  const s = addSession(b.w, { cwd: "/w/acme/api", agentName: "On b", turns: [{ user: "on b" }] });

  // Offered on one, joined on the other with the code on stdin.
  let showed;
  const code = new Promise((r) => { showed = r; });
  const offer = a.cli(["machine", "offer"], { onOut: (o) => { const m = o.match(/"code": "(\w+)"/); if (m) showed(m[1]); } });
  const c = await code;
  // The code is the command's that asked for it: no other one repeats it.
  assert.ok(!JSON.stringify(await a.ok("machine", "list")).includes(c));
  const wrong = await b.cli(["machine", "join"], { input: (c === "000000" ? "111111" : "000000") + "\n" });
  assert.equal(wrong.code, 1);
  assert.match(wrong.err, /refused|no_answer/);
  const joined = await b.cli(["machine", "join"], { input: c + "\n" });
  assert.equal(joined.code, 0, joined.err);
  const bKey = JSON.parse(joined.out).paired;
  const offered = await offer;
  assert.equal(offered.code, 0, offered.err);
  assert.match(offered.out, new RegExp(`"joined": "${bKey}"`));
  await until(a, (l) => l.machines.some((m) => m.device === bKey && m.online), "a to see b online");

  // b lets nobody in until it says so.
  const off = await a.cli(["session", "list", "--machine", bKey]);
  assert.deepEqual([off.code, off.err], [1, "hangar: remote_off\n"]);
  await b.ok("remote", "set", "--enabled", "on", "--yes");
  assert.deepEqual((await a.ok("session", "list", "--machine", bKey, "--fields", "id")), [{ id: s.id }]);
  // By the name it gives itself, or the start of its key.
  const { name } = (await a.ok("machine", "list")).machines.find((m) => m.device === bKey);
  for (const by of [name, name.toUpperCase(), bKey.slice(0, 8)]) assert.equal((await a.ok("machine", "info", "--machine", by)).name, name, by);
  await a.ok("session", "set", s.id, "--note", "from a", "--machine", name);
  assert.equal((await b.session(s.id)).note, "from a");
  assert.equal((await a.ok("session", "list")).length, 0, "a's own sessions are its own");
  for (const nobody of ["nobody", bKey.slice(0, 3)]) {
    const r = await a.cli(["session", "list", "--machine", nobody]);
    assert.deepEqual([r.code, r.err], [1, "hangar: unknown_machine\n"], nobody);
  }
  // What another machine may not ask is refused before it leaves.
  for (const args of [["account", "list"], ["opener", "list"], ["herdr", "status"]]) await a.ok(...args, "--machine", name);
  for (const args of [["insights", "show"], ["account", "add", "/x"], ["remote", "status"], ["detection", "run"], ["app", "quit"]]) {
    const r = await a.cli([...args, "--machine", name]);
    assert.equal(r.code, 2, args.join(" "));
    assert.match(r.err, /this machine only/);
  }
  // Ending a session there asks like ending one here.
  addLive(b.w, s);
  await waitFor(async () => (await b.session(s.id)).live);
  assert.equal((await a.cli(["session", "close", s.id, "--machine", name])).code, 3);
  assert.ok((await b.session(s.id)).live);
  assert.deepEqual(await a.ok("session", "close", s.id, "--machine", name, "--yes"), { closed: true });
  // b logged what was done to it, under a's key.
  const { log } = await b.ok("remote", "status");
  assert.ok(log.length >= 2 && log.every((e) => e.device === me.device), JSON.stringify(log));

  // The app's own flags do the same, in plain text.
  const d = await machine();
  await until(d, (l) => l.trust?.state === "not_paired", "the third to see an account it isn't in");
  const flagged = new Promise((r) => { showed = r; });
  const offerFlag = a.flag(["--offer"], { onOut: (o) => { const m = o.match(/^(\w+)\r?\n/); if (m) showed(m[1]); } });
  const pair = await d.flag(["--pair"], { input: (await flagged) + "\n" });
  assert.equal(pair.code, 0, pair.err);
  const dKey = pair.out.match(/^paired: (\S+)\r?\n$/)[1];
  assert.match((await offerFlag).out, new RegExp(`\njoined: ${dKey.replace(/[-]/g, "\\-")}\r?\n$`));

  // Taken off the account, once the person agreed.
  assert.equal((await a.cli(["machine", "remove", dKey])).code, 3);
  await a.ok("machine", "remove", dKey.slice(0, 10), "--yes");
  await until(a, (l) => !l.machines.some((m) => m.device === dKey), "d to be gone");
  await until(d, (l) => l.trust?.state !== "member", "d to see it");

  assert.equal((await b.cli(["machine", "recover", "--yes"])).err, "hangar: member\n");
  assert.equal((await b.cli(["machine", "sign-out"])).code, 3);
  await b.ok("machine", "sign-out", "--yes");
  // The connection it had goes on until it ends; started over, it has none.
  await b.ok("app", "quit");
  await b.exited;
  // The next command starts it, and stop() quits it by command.
  [b.proc, b.up] = [null, true];
  await until(b, (l) => l.link.state === "signed_out", "b to be signed out");
  const out = await b.cli(["session", "list", "--machine", me.device]);
  assert.deepEqual([out.code, out.err], [1, "hangar: signed_out\n"]);
});
