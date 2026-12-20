// The internet side of remote control on one machine, for the suites that need it: the relay (cloud/, under wrangler
// dev) and a stand-in auth.odahcam.com that signs real tokens.
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const crypto = require("node:crypto");
const { execFileSync, spawn } = require("node:child_process");

const WIN32 = process.platform === "win32";
const CLOUD = path.join(__dirname, "..", "cloud");
const WRANGLER = path.join(CLOUD, "node_modules", "wrangler", "bin", "wrangler.js");
// Why a suite can't have a relay here, or false.
const noRelay = !fs.existsSync(WRANGLER) && "run npm ci in cloud/ first";

// The same throwaway key as cloud/test/keys.ts.
const JWK = { crv: "Ed25519", d: "MMzR2wrhX4eTh9-w9B4ixJah0wVK1Nfc71Aw-ZnYM-Y", x: "NJwQUDRqiQgtgG7DCQ8gpi3P2-EfBpJkuMQEUJGpCf8", kty: "OKP" };
const JWKS = { keys: [{ crv: "Ed25519", x: JWK.x, kty: "OKP", kid: "test", alg: "EdDSA", use: "sig" }] };
const AUD = "https://hangar.odahcam.com";
const b64 = (s) => Buffer.from(s).toString("base64url");

function jwt(claims) {
  const head = b64(JSON.stringify({ alg: "EdDSA", kid: "test" }));
  const body = b64(JSON.stringify(claims));
  const key = crypto.createPrivateKey({ key: JWK, format: "jwk" });
  return `${head}.${body}.${crypto.sign(null, Buffer.from(`${head}.${body}`), key).toString("base64url")}`;
}

async function freePort() {
  const s = http.createServer().listen(0, "127.0.0.1");
  await new Promise((r) => s.once("listening", r));
  const { port } = s.address();
  await new Promise((r) => s.close(r));
  return port;
}

async function startRelay() {
  // A fresh account each run: the relay's storage would otherwise remember the last run's chain.
  const sub = `user-${crypto.randomUUID()}`;
  let issuerUrl;
  // The sign-ins that asked for a nonce (a recovery's), by the code their callback carries.
  const nonces = new Map();
  const issuer = http.createServer((req, res) => {
    let body = "";
    req.on("data", (d) => { body += d; });
    req.on("end", () => {
      const now = Math.floor(Date.now() / 1000);
      if (req.url === "/api/auth/oauth2/token") {
        const access = jwt({ iss: issuerUrl, aud: [AUD], azp: "hangar", sub, iat: now, exp: now + 3600 });
        const nonce = nonces.get(new URLSearchParams(body).get("code"));
        const id = nonce && jwt({ iss: issuerUrl, aud: "hangar", sub, iat: now, exp: now + 3600, auth_time: now, nonce });
        res.end(JSON.stringify({ access_token: access, refresh_token: crypto.randomUUID(), token_type: "Bearer", ...(id && { id_token: id }) }));
      } else if (req.url === "/api/oauth2/refresh-status") {
        res.end(JSON.stringify({ status: "current" }));
      } else {
        res.statusCode = 404;
        res.end("{}");
      }
    });
  }).listen(0, "127.0.0.1");
  await new Promise((r) => issuer.once("listening", r));
  issuerUrl = `http://127.0.0.1:${issuer.address().port}`;

  let port;
  const vars = { ISSUER: issuerUrl, JWKS: JSON.stringify(JWKS), ALLOWED_SUBS: "*" };
  const state = fs.mkdtempSync(path.join(os.tmpdir(), "hangar-relay-"));
  // Its own group (on Windows, its own tree), so stop() takes the relay's children down too.
  let relay;
  const start = async () => {
    port = await freePort();
    relay = spawn(process.execPath, [WRANGLER, "dev", "--local", "--ip", "127.0.0.1", "--port", String(port), "--inspector-port", String(await freePort()),
      "--show-interactive-dev-session=false", "--persist-to", state, ...Object.entries(vars).flatMap(([k, v]) => ["--var", `${k}:${v}`])],
    { cwd: CLOUD, stdio: ["ignore", "pipe", "pipe"], detached: !WIN32 });
    let log = "";
    await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("relay did not start:\n" + log)), 60000);
      const on = (d) => { log += d; if (/Ready on/.test(log)) { clearTimeout(t); resolve(); } };
      relay.stdout.on("data", on);
      relay.stderr.on("data", on);
      relay.on("exit", (c) => { clearTimeout(t); reject(new Error(`relay exited ${c}:\n${log}`)); });
    });
  };
  const stop = () => {
    relay.removeAllListeners("exit");
    try {
      if (WIN32) execFileSync("taskkill", ["/pid", String(relay.pid), "/t", "/f"], { stdio: "ignore" });
      else process.kill(-relay.pid, "SIGKILL");
    } catch {}
    // Windows keeps its files a moment longer; left to the temp folder's own cleanup then.
    try { fs.rmSync(state, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 }); } catch {}
    issuer.close();
  };
  for (let tries = 3; ; tries--) {
    try {
      await start();
      break;
    } catch (e) {
      // Another suite's relay took the port between its being found free and used: another port.
      if (tries > 1 && /Address already in use/i.test(e.message)) continue;
      stop();
      throw e;
    }
  }
  return {
    stop,
    // What points a Hangar (a debug build) at it, with an identity of its own kept in `secrets`.
    env: (secrets) => ({ HANGAR_TEST_CLOUD: "1", HANGAR_RELAY_URL: `ws://127.0.0.1:${port}/v1/connect`, HANGAR_AUTH_ISSUER: issuerUrl, HANGAR_SECRETS_DIR: secrets }),
    // The link the browser would bring back from the sign-in page at `url`.
    callback(url) {
      const asked = new URL(url).searchParams, code = crypto.randomUUID();
      if (asked.get("nonce")) nonces.set(code, asked.get("nonce"));
      return `hangar://auth/callback?code=${code}&state=${asked.get("state")}&iss=${encodeURIComponent(issuerUrl)}`;
    },
    // What the account keeps about a recovery (cloud/src/account.ts's meta), changed as time passing would: the day
    // members have to veto one, the hour between two requests.
    meta(sql) {
      const { DatabaseSync } = require("node:sqlite");
      const files = fs.readdirSync(state, { recursive: true }).filter((f) => f.endsWith(".sqlite")).map((f) => path.join(state, f));
      let changed = 0;
      for (const f of files) {
        const db = new DatabaseSync(f);
        try {
          db.exec("pragma busy_timeout = 5000");
          if (db.prepare("select 1 from sqlite_master where name = 'meta'").get()) changed += Number(db.prepare(sql).run().changes);
        } finally {
          db.close();
        }
      }
      if (changed !== 1) throw new Error(`${sql}: changed ${changed} rows`);
    },
  };
}

module.exports = { noRelay, startRelay };
