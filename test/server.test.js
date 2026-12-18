// hangar-server's own HTTP (core/src/bin/hangar-server.rs), as a browser and the suites use it, and the harness that
// starts it.
const { test, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const net = require("node:net");
const { makeWorld, addSession, startServer, cleanup, waitFor } = require("./helpers");

let w, srv, socks;
beforeEach(() => { w = makeWorld(); socks = []; });
afterEach(async () => { socks.forEach((s) => s.destroy()); await srv?.stop(); srv = null; cleanup(w); });

// A connection left open: `send` writes raw bytes, `status(n)` waits for the nth answer's status.
function connect() {
  const s = net.connect(srv.port, "127.0.0.1");
  socks.push(s);
  let got = "", closed = false;
  s.setEncoding("latin1").on("data", (d) => { got += d; }).on("close", () => { closed = true; }).on("error", () => {});
  return {
    send: (text) => s.write(text),
    status: (n = 1) => waitFor(() => [...got.matchAll(/HTTP\/1\.1 (\d{3})/g)][n - 1]?.[1], { timeout: 5000, every: 10 }).then(Number),
    closed: () => waitFor(() => closed, { timeout: 5000, every: 10 }),
    text: () => got,
  };
}
const get = (path, extra = "") => `GET ${path} HTTP/1.1\r\nhost: 127.0.0.1:${srv.port}\r\n${extra}\r\n`;
const patch = (id, body, length = Buffer.byteLength(body)) =>
  `PATCH /api/session/${id} HTTP/1.1\r\nHost: 127.0.0.1:${srv.port}\r\nX-Hangar: 1\r\nContent-Length: ${length}\r\n\r\n${body}`;

test("connections opened at once and kept open, as a browser's, are all answered", async () => {
  // Rounds: which connection was left without a thread used to depend on how fast the pool's woke.
  for (let round = 0; round < 12; round++) {
    srv = await startServer(w);
    const cs = Array.from({ length: 6 }, connect);
    cs.forEach((c) => c.send(get("/api/sessions")));
    assert.deepEqual(await Promise.all(cs.map((c) => c.status())), Array(6).fill(200), `round ${round}`);
    await srv.stop();
  }
});

test("a connection that sends nothing doesn't hold the others", async () => {
  srv = await startServer(w);
  Array.from({ length: 12 }, connect);
  const c = connect();
  c.send(get("/api/sessions"));
  assert.equal(await c.status(), 200);
});

test("a connection is used again, requests sent together included, and closed when asked", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  const c = connect();
  c.send(patch(s.id, JSON.stringify({ note: "olá, ação" })) + get("/i18n.js"));
  assert.deepEqual([await c.status(1), await c.status(2)], [200, 200]);
  c.send(get("/nothing", "Connection: close\r\n"));
  assert.equal(await c.status(3), 404);
  await c.closed();
  assert.equal((await srv.session(s.id)).note, "olá, ação");
});

test("a request that can't be read is refused and its connection closed, the server still answering", async () => {
  const s = addSession(w, { turns: [{ user: "a" }] });
  srv = await startServer(w);
  for (const [status, text] of [
    [400, "nonsense\r\n\r\n"],
    [400, `GET / HTTP/1.1\r\nno colon\r\n\r\n`],
    [400, patch(s.id, "", "many")],
    [400, get("/", `x: ${"a".repeat(70000)}\r\n`)],
    [411, `PATCH /api/session/${s.id} HTTP/1.1\r\nhost: 127.0.0.1:${srv.port}\r\nx-hangar: 1\r\ntransfer-encoding: chunked\r\n\r\n`],
    [413, patch(s.id, "", 1_000_001)],
  ]) {
    const c = connect();
    c.send(text);
    assert.equal(await c.status(), status, text.slice(0, 60));
    await c.closed();
  }
  assert.equal((await srv.session(s.id)).status, "todo");
});

test("a server that doesn't come up fails the start and is stopped", async () => {
  const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
  const code = "process.stderr.write('pid ' + process.pid); setInterval(() => {}, 1000)";
  const e = await startServer(w, {}, { bin: process.execPath, args: ["-e", code], startTimeout: 2000 }).then(() => null, (e) => e);
  const pid = Number(e?.message.match(/server did not start: pid (\d+)/)?.[1]);
  assert.ok(pid, e?.message);
  await waitFor(() => !alive(pid), { timeout: 5000 });
});

test("a server that exits at once says with what", async () => {
  await assert.rejects(startServer(w, {}, { bin: process.execPath, args: ["-e", "console.error('no db'); process.exit(3)"] }), /server exited 3: no db/);
});
