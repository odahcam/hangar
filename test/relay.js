// The internet side of remote control on one machine, for the suites that need it: the relay (cloud/, under wrangler
// dev) and a stand-in auth.odahcam.com that signs real tokens.
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const crypto = require("node:crypto");
const { spawn } = require("node:child_process");

const CLOUD = path.join(__dirname, "..", "cloud");
// Why a suite can't have a relay here, or false.
const noRelay = !fs.existsSync(path.join(CLOUD, "node_modules", "wrangler")) && "run npm ci in cloud/ first";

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
  const issuer = http.createServer((req, res) => {
    req.on("data", () => {});
    req.on("end", () => {
      const now = Math.floor(Date.now() / 1000);
      if (req.url === "/api/auth/oauth2/token") {
        const access = jwt({ iss: issuerUrl, aud: [AUD], azp: "hangar", sub, iat: now, exp: now + 3600 });
        res.end(JSON.stringify({ access_token: access, refresh_token: crypto.randomUUID(), token_type: "Bearer" }));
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

  const port = await freePort();
  const vars = { ISSUER: issuerUrl, JWKS: JSON.stringify(JWKS), ALLOWED_SUBS: "*" };
  const state = fs.mkdtempSync(path.join(os.tmpdir(), "hangar-relay-"));
  const relay = spawn("npx", ["wrangler", "dev", "--local", "--ip", "127.0.0.1", "--port", String(port), "--show-interactive-dev-session=false", "--persist-to", state,
    ...Object.entries(vars).flatMap(([k, v]) => ["--var", `${k}:${v}`])], { cwd: CLOUD, stdio: ["ignore", "pipe", "pipe"], detached: true });
  const stop = () => {
    relay.removeAllListeners("exit");
    try { process.kill(-relay.pid, "SIGKILL"); } catch {}
    fs.rmSync(state, { recursive: true, force: true });
    issuer.close();
  };
  let log = "";
  try {
    await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("relay did not start:\n" + log)), 60000);
      const on = (d) => { log += d; if (/Ready on/.test(log)) { clearTimeout(t); resolve(); } };
      relay.stdout.on("data", on);
      relay.stderr.on("data", on);
      relay.on("exit", (c) => { clearTimeout(t); reject(new Error(`relay exited ${c}:\n${log}`)); });
    });
  } catch (e) {
    stop();
    throw e;
  }
  return {
    stop,
    // What points a Hangar (a debug build) at it, with an identity of its own kept in `secrets`.
    env: (secrets) => ({ HANGAR_TEST_CLOUD: "1", HANGAR_RELAY_URL: `ws://127.0.0.1:${port}/v1/connect`, HANGAR_AUTH_ISSUER: issuerUrl, HANGAR_SECRETS_DIR: secrets }),
    // The link the browser would bring back from the sign-in page at `url`.
    callback: (url) => `hangar://auth/callback?code=c0de&state=${new URL(url).searchParams.get("state")}&iss=${encodeURIComponent(issuerUrl)}`,
  };
}

module.exports = { noRelay, startRelay };
