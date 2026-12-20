// Remote control end to end on one machine: the relay (cloud/, under wrangler dev), a stand-in auth.odahcam.com that
// signs real tokens, and two Hangars with identities of their own. The first roots the account's device chain, the
// second pairs with a code, and then one drives the other through the relay. In a folder of its own because `npm test`
// runs it after the others: beside them, the relay slows a Windows runner enough to fail the ones that wait on a process.
const { test, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { makeWorld, addSession, startServer, cleanup } = require("../helpers");
const { noRelay: skip, startRelay } = require("../relay");

let relay;
const worlds = [], servers = [];

before(async () => { if (!skip) relay = await startRelay(); });

after(async () => {
  for (const s of servers) await s.stop();
  for (const w of worlds) cleanup(w);
  relay?.stop();
});

async function hangar() {
  const w = makeWorld();
  worlds.push(w);
  const env = relay.env(fs.mkdtempSync(path.join(w.root, "secrets-")));
  const h = { w, srv: await startServer(w, env) };
  servers.push(h.srv);
  // The same machine started over: its identity, sign-in and pin kept, its sessions with the others gone.
  h.restart = async () => {
    await h.srv.stop();
    h.srv = await startServer(w, env);
    servers.push(h.srv);
  };
  return h;
}

async function signIn(srv) {
  const { url } = (await srv.api("POST", "/api/cloud/login")).json;
  assert.deepEqual((await srv.api("POST", "/api/cloud/callback", { url: relay.callback(url) })).json, { ok: true });
}

async function until(srv, pred, what) {
  for (let i = 0; i < 150; i++) {
    const s = (await srv.api("GET", "/api/cloud")).json;
    if (pred(s)) return s;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`timed out waiting for ${what}: ${JSON.stringify((await srv.api("GET", "/api/cloud")).json)}`);
}

test("the first machine roots the chain, the second pairs with a code, and one drives the other", { skip, timeout: 120000 }, async () => {
  const a = await hangar();
  const b = await hangar();
  const session = addSession(b.w, { turns: [{ user: "on b" }] });

  await signIn(a.srv);
  const sa = await until(a.srv, (s) => s.trust?.state === "member", "a to root the chain");
  assert.equal(sa.machines.length, 1);

  await signIn(b.srv);
  await until(b.srv, (s) => s.trust?.state === "not_paired", "b to see a chain it isn't in");

  // A wrong code first: refused, and b stays out.
  const { code } = (await a.srv.api("POST", "/api/cloud/offer")).json;
  const wrong = code === "000000" ? "111111" : "000000";
  await b.srv.api("POST", "/api/cloud/join", { code: wrong });
  await until(b.srv, (s) => !s.joining, "the wrong code to be refused");
  assert.equal((await b.srv.api("GET", "/api/cloud")).json.trust.state, "not_paired");

  await b.srv.api("POST", "/api/cloud/join", { code });
  const sb = await until(b.srv, (s) => s.trust?.state === "member", "b to be paired");
  assert.equal(sb.machines.length, 2);
  await until(a.srv, (s) => s.machines.length === 2 && s.machines.every((m) => m.online), "a to see b online");

  // b hasn't allowed remote control yet.
  const call = (method, p, body) => a.srv.api("POST", "/api/cloud/call", { device: sb.device, method, path: p, body });
  assert.deepEqual((await call("GET", "/api/sessions")).json, { error: "remote_off" });
  await b.srv.api("PATCH", "/api/remote", { enabled: true });
  const list = (await call("GET", "/api/sessions")).json;
  assert.deepEqual(list.map((s) => s.id), [session.id]);
  assert.equal((await call("PATCH", `/api/session/${session.id}`, { note: "from a" })).status, 200);
  assert.equal((await b.srv.session(session.id)).note, "from a");
  assert.deepEqual((await call("POST", "/api/classify")).json, { error: "remote_forbidden" });
  // b logged it under a's device key.
  const { log } = (await b.srv.api("GET", "/api/remote")).json;
  assert.deepEqual(log.map((e) => [e.device, e.method]), [[sa.device, "PATCH"]]);

  // b starts over: a's session to it is gone on b's side, and a learns it from the first frame b can't read. A read
  // is sent again on a new session and answered; a change fails at once (it isn't repeated). Neither waits out the
  // 20 s timeout.
  const timed = async (f) => { const t = Date.now(); const r = await f(); return { r, ms: Date.now() - t }; };
  const back = async () => {
    await b.restart();
    await until(b.srv, (s) => s.trust?.state === "member" && s.link.state === "online", "b to be back");
  };
  await back();
  const read = await timed(() => call("GET", "/api/sessions"));
  assert.ok(read.ms < 5000, `the read took ${read.ms} ms: ${read.r.text}`);
  assert.deepEqual(read.r.json.map((s) => s.id), [session.id]);
  await back();
  const change = await timed(() => call("PATCH", `/api/session/${session.id}`, { note: "again" }));
  assert.deepEqual(change.r.json, { error: "machine_reset" });
  assert.ok(change.ms < 5000, `the change took ${change.ms} ms`);
  assert.equal((await b.srv.session(session.id)).note, "from a");
});
