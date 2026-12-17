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
      m.set(k, { body: new Response(body).body, httpEtag: `"etag-${k}"` }),
    get: async (k) => m.get(k) ?? null,
    delete: async (k) => m.delete(k),
    _map: m,
  };
}

const ctx = { waitUntil: (p) => p?.catch(() => {}) };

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
