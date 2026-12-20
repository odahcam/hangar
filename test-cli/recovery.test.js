// `machine recover` end to end: an account whose machines are lost starts over from one that isn't in it. The relay
// gives its members a day to veto; here that day passes by changing what the local relay keeps (test/relay.js).
const { test, before, after } = require("node:test");
const assert = require("node:assert/strict");
const { makeAccount } = require("./app");

let account;
before(async () => { account = await makeAccount(); });
after(() => account?.stop());

test("machine recover: a member there vetoes it; with none left, the account starts over with this machine", { timeout: 240000 }, async () => {
  const { machine, until, relay } = account;
  const old = await machine();
  const { device: oldKey } = await until(old, (s) => s.trust?.state === "member", "the first machine to root the account");
  const now = await machine();
  const { device: nowKey } = await until(now, (s) => s.trust?.state === "not_paired", "the second to see an account it isn't in");

  // A member has nothing to recover; anyone else's go-ahead comes first.
  const member = await old.cli(["machine", "recover", "--yes"]);
  assert.deepEqual([member.code, member.out, member.err], [1, "", "hangar: member\n"]);
  assert.equal((await now.cli(["machine", "recover"])).code, 3);

  // The address asks for a sign-in right now, tied to this connection: an older one wouldn't do.
  const recover = async () => {
    const { url } = await now.ok("machine", "recover", "--yes");
    const asked = new URL(url).searchParams;
    assert.equal(asked.get("prompt"), "login");
    assert.ok(asked.get("nonce"));
    await now.flag([relay.callback(url)]);
  };

  // With the old machine online the request is vetoed: the account stays as it was.
  await recover();
  await new Promise((r) => setTimeout(r, 2000));
  assert.deepEqual([(await now.ok("machine", "list")).trust.state, (await now.ok("machine", "list")).reset], ["not_paired", null]);
  assert.equal((await old.ok("machine", "list")).trust.state, "member");
  // It did reach the relay, which takes one an hour: that hour passes.
  relay.meta("update meta set value = '1' where key = 'reset_requested'");

  // The old machine is gone. The request waits for its day, and nothing changes before.
  await old.ok("app", "quit");
  await old.exited;
  await recover();
  const waiting = await until(now, (s) => s.reset, "the recovery to be under way");
  assert.ok(waiting.reset > Date.now() + 23 * 3600e3, String(waiting.reset));
  assert.equal(waiting.trust.state, "not_paired");

  // The day passes; the relay sees it at the next connection.
  relay.meta("update meta set value = '1' where key = 'reset_due'");
  await now.ok("app", "quit");
  await now.exited;
  [now.proc, now.up] = [null, true];
  const after = await until(now, (s) => s.trust?.state === "member", "the account to start over with this machine");
  assert.deepEqual(after.machines.map((m) => m.device), [nowKey]);
  assert.equal(after.reset, null);

  // The old machine comes back to an account that is no longer its own.
  [old.proc, old.up] = [null, true];
  const back = await until(old, (s) => s.trust?.state === "refused", "the old machine to be out");
  assert.deepEqual(back.machines, []);
  assert.notEqual(oldKey, nowKey);
});
