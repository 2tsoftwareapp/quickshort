// node --test worker.test.js — the worker's fetch handler against in-
// memory KV/R2 mocks. No Miniflare; the logic under test (limits,
// magic bytes, revoke semantics) is plain JS.
import test from "node:test";
import assert from "node:assert/strict";
import worker from "./worker.js";

function kv() {
  const m = new Map();
  return {
    get: async (k) => m.get(k) ?? null,
    put: async (k, v) => m.set(k, v),
    delete: async (k) => m.delete(k),
    list: async ({ prefix }) => ({
      keys: [...m.keys()].filter((k) => k.startsWith(prefix)).map((name) => ({ name })),
      list_complete: true,
    }),
    _map: m,
  };
}

function blob() {
  const m = new Map();
  return {
    put: async (k, body) =>
      m.set(k, {
        body: new Response(body).body,
        httpEtag: `"etag-${k}"`,
        arrayBuffer: async () => new Response(body).arrayBuffer(),
      }),
    get: async (k) => m.get(k) ?? null,
    delete: async (k) => m.delete(k),
    _map: m,
  };
}

const pending = [];
const ctx = { waitUntil: (p) => pending.push(p?.catch(() => {})) };
const flush = () => Promise.all(pending);

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4]);
const WEBP = new Uint8Array([82, 73, 70, 70, 4, 0, 0, 0, 87, 69, 66, 80, 1]);

function uploadReq(body = PNG, ct = "image/png", ip = "1.2.3.4", qs = "") {
  return new Request(`https://share.test/u${qs}`, {
    method: "POST",
    headers: { "content-type": ct, "cf-connecting-ip": ip },
    body,
  });
}

const envOf = (extra = {}) => ({ SHARE: kv(), BLOB: blob(), ...extra });

test("upload stores blob+meta and returns a deletable link", async () => {
  const env = envOf();
  const res = await worker.fetch(uploadReq(), env, ctx);
  assert.equal(res.status, 200);
  const { url, delete_key } = await res.json();
  const id = url.split("/").pop();
  assert.match(id, /^[a-f0-9]{32}$/);
  assert.equal(env.BLOB._map.size, 1);
  const meta = JSON.parse(env.SHARE._map.get(`meta:${id}`));
  assert.equal(meta.ext, "png");

  const del = await worker.fetch(
    new Request(url, { method: "DELETE", headers: { "x-delete-key": delete_key } }),
    env,
    ctx,
  );
  assert.equal(del.status, 200);
  assert.equal(env.BLOB._map.size, 0);
  const raw = await worker.fetch(new Request(`${url}.png`), env, ctx);
  assert.equal(raw.status, 404);
});

test("a body that is not the declared image type is refused", async () => {
  const env = envOf();
  for (const [body, ct] of [
    [new Uint8Array([0x50, 0x4b, 3, 4, 5, 6, 7, 8]), "image/png"], // zip as png
    [PNG, "image/webp"], // png bytes as webp
  ]) {
    const res = await worker.fetch(uploadReq(body, ct), env, ctx);
    assert.equal(res.status, 415, ct);
  }
  assert.equal(env.BLOB._map.size, 0);
});

test("the atomic rate limiter refuses past the cap", async () => {
  const env = envOf({
    RATE_LIMIT: { limit: async () => ({ success: false }) },
  });
  const res = await worker.fetch(uploadReq(), env, ctx);
  assert.equal(res.status, 429);
});

test("the KV fallback cap holds at 30/day and the byte cap binds", async () => {
  const env = envOf();
  const today = new Date().toISOString().slice(0, 10);
  env.SHARE._map.set(`rl:1.2.3.4:${today}`, "30");
  assert.equal((await worker.fetch(uploadReq(), env, ctx)).status, 429);

  const env2 = envOf();
  env2.SHARE._map.set(`rlb:1.2.3.4:${today}`, String(301 * 1024 * 1024));
  assert.equal((await worker.fetch(uploadReq(), env2, ctx)).status, 429);
});

test("raw serves private+ETag, honours 304, and is not publicly cacheable", async () => {
  const env = envOf();
  const res = await worker.fetch(uploadReq(), env, ctx);
  const { url } = await res.json();
  const raw = await worker.fetch(new Request(`${url}.png`), env, ctx);
  assert.equal(raw.status, 200);
  assert.match(raw.headers.get("cache-control"), /private/);
  assert.doesNotMatch(raw.headers.get("cache-control"), /public/);
  const etag = raw.headers.get("etag");
  const again = await worker.fetch(
    new Request(`${url}.png`, { headers: { "if-none-match": etag } }),
    env,
    ctx,
  );
  assert.equal(again.status, 304);
});

test("enc uploads skip the magic check and burn dies after one read", async () => {
  const env = envOf();
  // ciphertext has no image magic — only ?enc=1 lets octet-stream through
  const cipher = new Uint8Array([9, 9, 9, 9, 1, 2, 3, 4, 5, 6, 7, 8]);
  const res = await worker.fetch(
    uploadReq(cipher, "application/octet-stream", "1.2.3.4", "?enc=1&burn=1"),
    env,
    ctx,
  );
  assert.equal(res.status, 200);
  const { url } = await res.json();
  const id = url.split("/").pop();
  const meta = JSON.parse(env.SHARE._map.get(`meta:${id}`));
  assert.equal(meta.ext, "bin");
  assert.equal(meta.enc, true);
  assert.equal(meta.burn, true);

  const first = await worker.fetch(new Request(`${url}.bin`), env, ctx);
  assert.equal(first.status, 200);
  assert.match(first.headers.get("cache-control"), /no-store/);
  await flush();
  const second = await worker.fetch(new Request(`${url}.bin`), env, ctx);
  assert.equal(second.status, 404);

  // and without ?enc=1 the same bytes are refused
  const env2 = envOf();
  const bad = await worker.fetch(uploadReq(cipher, "application/octet-stream"), env2, ctx);
  assert.equal(bad.status, 415);
});

test("an expired link answers 410 and drops its blob", async () => {
  const env = envOf();
  const res = await worker.fetch(
    uploadReq(PNG, "image/png", "1.2.3.4", "?ttl=1"),
    env,
    ctx,
  );
  const { url } = await res.json();
  const id = url.split("/").pop();
  const meta = JSON.parse(env.SHARE._map.get(`meta:${id}`));
  assert.ok(meta.exp > 0);
  // age it past its expiry
  meta.exp = 1;
  env.SHARE._map.set(`meta:${id}`, JSON.stringify(meta));

  const raw = await worker.fetch(new Request(`${url}.png`), env, ctx);
  assert.equal(raw.status, 410);
  await flush();
  assert.equal(env.BLOB._map.size, 0);
  assert.equal(env.SHARE._map.get(`meta:${id}`), undefined);
});

test("the enc landing page loads /d.js and leaks no og:image", async () => {
  const env = envOf();
  const res = await worker.fetch(
    uploadReq(new Uint8Array([1, 2, 3]), "application/octet-stream", "1.2.3.4", "?enc=1&pw=1"),
    env,
    ctx,
  );
  const { url } = await res.json();
  const page = await worker.fetch(new Request(url), env, ctx);
  const html = await page.text();
  assert.match(html, /src="\/d\.js"/);
  assert.doesNotMatch(html, /og:image/);
  assert.match(page.headers.get("content-security-policy"), /script-src 'self'/);

  const js = await worker.fetch(new Request("https://share.test/d.js"), env, ctx);
  assert.equal(js.status, 200);
  assert.match(await js.text(), /AES-GCM/);
});

// --- #166 observability ---------------------------------------------------

function captureLogs(fn) {
  const lines = [];
  const orig = console.log;
  console.log = (line) => lines.push(line);
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      console.log = orig;
    })
    .then(() => lines.map((l) => JSON.parse(l)));
}

test("healthz returns JSON with version and binding status", async () => {
  const env = envOf();
  const res = await worker.fetch(new Request("https://share.test/healthz"), env, ctx);
  assert.equal(res.status, 200);
  const body = await res.json();
  assert.equal(body.status, "ok");
  assert.equal(typeof body.version, "string");
  assert.deepEqual(body.bindings, { kv: true, r2: true });
});

test("healthz degrades when a binding is missing", async () => {
  const res = await worker.fetch(new Request("https://share.test/healthz"), { SHARE: kv() }, ctx);
  assert.equal(res.status, 503);
  const body = await res.json();
  assert.equal(body.status, "degraded");
  assert.equal(body.bindings.r2, false);
});

test("request logs are structured and carry no ip or share id", async () => {
  const env = envOf();
  const logs = await captureLogs(async () => {
    const res = await worker.fetch(uploadReq(), env, ctx);
    assert.equal(res.status, 200);
  });
  const line = logs.find((l) => l.event === "req");
  assert.ok(line, "a req log line exists");
  assert.equal(line.route, "upload");
  assert.equal(line.status, 200);
  assert.equal(typeof line.ms, "number");
  assert.equal(typeof line.reqid, "string");
  const raw = JSON.stringify(line);
  assert.ok(!raw.includes("1.2.3.4"), "no client IP in logs");
});

test("cron sweep logs counts and never silently swallows errors", async () => {
  const env = envOf();
  // Seed one expired share straight into the mocks.
  const old = Math.floor(Date.now() / 1000) - 40 * 86400;
  await env.SHARE.put(
    "meta:deadbeefdeadbeefdeadbeefdeadbeef",
    JSON.stringify({ ext: "png", created: old, last_access: old, hits: 0 }),
  );
  await env.BLOB.put("shares/deadbeefdeadbeefdeadbeefdeadbeef.png", PNG);

  const logs = await captureLogs(() => worker.scheduled({}, env, ctx));
  const line = logs.find((l) => l.event === "cron_sweep");
  assert.ok(line, "a cron summary line exists");
  assert.equal(line.deleted, 1);
  assert.equal(line.errors, 0);
  assert.equal(line.scanned, 1);
  assert.equal(env.SHARE._map.size, 0, "expired meta removed");
  assert.equal(env.BLOB._map.size, 0, "expired blob removed");
});

test("cron counts per-key failures instead of dying silently", async () => {
  const env = envOf();
  const old = Math.floor(Date.now() / 1000) - 40 * 86400;
  await env.SHARE.put(
    "meta:deadbeefdeadbeefdeadbeefdeadbeef",
    JSON.stringify({ ext: "png", created: old, last_access: old, hits: 0 }),
  );
  // Blob delete that always fails — partial infrastructure outage.
  env.BLOB.delete = async () => {
    throw new Error("r2 down");
  };
  const logs = await captureLogs(() => worker.scheduled({}, env, ctx));
  const line = logs.find((l) => l.event === "cron_sweep");
  assert.equal(line.errors, 1);
  assert.equal(line.deleted, 0);
});

test("recently accessed shares survive the cron sweep", async () => {
  const env = envOf();
  const now = Math.floor(Date.now() / 1000);
  await env.SHARE.put(
    "meta:livebeeflivebeeflivebeeflivebeeff",
    JSON.stringify({ ext: "png", created: now - 86400, last_access: now, hits: 3 }),
  );
  await worker.scheduled({}, env, ctx);
  assert.equal(env.SHARE._map.size, 1, "hot share untouched");
});
