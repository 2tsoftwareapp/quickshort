// node --test worker.test.js — the worker's fetch handler against in-
// memory KV/R2 mocks. No Miniflare; the logic under test (limits,
// magic bytes, revoke semantics) is plain JS.
import test from "node:test";
import assert from "node:assert/strict";
import worker from "./worker.js";

function kv() {
  const m = new Map();
  const meta = new Map();
  const PAGE = 512;
  return {
    gets: 0,
    get: async (k) => (kv.gets++, m.get(k) ?? null),
    put: async (k, v, o = {}) => (m.set(k, v), meta.set(k, o.metadata ?? null)),
    delete: async (k) => (m.delete(k), meta.delete(k)),
    list: async ({ prefix, cursor, limit = 1000 }) => {
      const names = [...m.keys()].filter((k) => k.startsWith(prefix)).sort();
      const start = cursor ? names.indexOf(cursor) + 1 : 0;
      const slice = names.slice(start, start + Math.min(limit, PAGE));
      const last = slice.at(-1);
      return {
        keys: slice.map((name) => ({ name, metadata: meta.get(name) })),
        list_complete: start + slice.length >= names.length,
        cursor: last,
      };
    },
    _map: m,
  };
}
kv.gets = 0;

function blob() {
  const m = new Map();
  return {
    put: async (k, body) =>
      m.set(k, { body: new Response(body).body, httpEtag: `"etag-${k}"` }),
    get: async (k) => m.get(k) ?? null,
    delete: async (k) => m.delete(k),
    _map: m,
  };
}

const ctx = { waitUntil: (p) => p?.catch(() => {}) };
// Tracks waitUntil work so tests can await background promises.
const trackedCtx = () => {
  const pending = [];
  return {
    waitUntil: (p) => pending.push(p?.catch(() => {})),
    drain: () => Promise.all(pending),
  };
};

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4]);
const WEBP = new Uint8Array([82, 73, 70, 70, 4, 0, 0, 0, 87, 69, 66, 80, 1]);

function uploadReq(body = PNG, ct = "image/png", ip = "1.2.3.4") {
  return new Request("https://share.test/u", {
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

test("sweep drains a 5k-share backlog in bounded runs and uses no per-key gets", async () => {
  const env = envOf();
  const now = Math.floor(Date.now() / 1000);
  const old = now - 31 * 86400;
  for (let i = 0; i < 5000; i++) {
    const id = i.toString(16).padStart(32, "0");
    const stale = i % 2 === 0;
    const m = { ext: "png", created: old, last_access: stale ? old : now, dk: "x" };
    // mirror the metadata write path used by upload/touch
    await env.SHARE.put(`meta:${id}`, JSON.stringify(m), {
      metadata: { ext: "png", created: m.created, last_access: m.last_access },
    });
    if (stale) env.BLOB._map.set(`shares/${id}.png`, { body: null });
  }
  kv.gets = 0;
  // Hourly runs with a 400-key batch: 5000 keys need ~13 invocations,
  // each bounded — where the old all-in-one cron truncated silently.
  for (let runs = 0; runs < 20 && [...env.SHARE._map.keys()].some((k) => k.startsWith("meta:")); runs++) {
    const c = trackedCtx();
    await worker.scheduled({}, env, c);
    await c.drain();
  }
  assert.equal([...env.SHARE._map.keys()].filter((k) => k.startsWith("meta:")).length, 2500);
  assert.equal(env.BLOB._map.size, 0);
  // metadata carried the decision — no get() per listed key
  assert.equal(kv.gets <= 20, true, `kv gets ${kv.gets}`);
});
