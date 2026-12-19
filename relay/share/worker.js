// quickshort-share — image share-link relay.
//
// POST   /u            -> { url, delete_key, expires_in } — stores the
//                         image in R2 and a small meta:<id> record in
//                         KV. Body is image/webp or image/png.
// GET    /s/<id>       -> static landing page: image centered, house
//                         ad, optional ad-network slot (ADS_ENABLED).
// GET    /s/<id>.<ext> -> raw image bytes (ext = webp|png|bin). This is
//                         what og:image and chat unfurlers fetch. `bin`
//                         is AES-256-GCM ciphertext for E2EE links —
//                         the key only lives in the URL fragment.
// GET    /d.js         -> the E2EE landing page's static decrypt script.
// DELETE /s/<id>[.<ext>] -> revoke early; needs the X-Delete-Key header
//                         that only the uploader received. KV stores
//                         SHA-256(key), never the key itself. The page
//                         path is accepted because released clients
//                         (<= 0.4.4) delete the link they were given.
//
// Retention: a daily cron drops shares nobody requested in
// RETENTION_S (30 d). Reads refresh meta.last_access throttled to
// once per ACCESS_FLUSH_S so hot links stay alive without burning
// the KV-write quota. An R2 bucket lifecycle rule (90 d) is the hard
// backstop for orphaned blobs; meta TTL mirrors it.
//
// Abuse controls: 12 MB cap, 30 uploads/IP/day. The client binary is
// public so no real auth is possible; unguessable 128-bit ids keep
// shared files private by obscurity.
const MAX_BYTES = 12 * 1024 * 1024;
const RETENTION_S = 30 * 24 * 3600;
const META_TTL_S = 90 * 24 * 3600;
const ACCESS_FLUSH_S = 3600;
const RATE_PER_DAY = 30;
// uploaded bytes per IP per day on top of the count cap — turns the
// bucket back from "free file host" into a screenshot relay
const BYTES_PER_DAY = 300 * 1024 * 1024;
const TYPES = { "image/webp": "webp", "image/png": "png" };
// E2EE uploads arrive as octet-stream and are stored as .bin — the
// magic-byte check can't apply to ciphertext, `?enc=1` attests intent.
const ENC_CT = "application/octet-stream";

// The client says image/png — check the bytes too. Anything else is a
// file store with an image extension.
const MAGIC = {
  "image/png": [0x89, 0x50, 0x4e, 0x47],
};
function hasMagic(ct, body) {
  const b = new Uint8Array(body, 0, Math.min(12, body.byteLength));
  if (ct === "image/png") {
    return MAGIC["image/png"].every((v, i) => b[i] === v);
  }
  if (ct === "image/webp") {
    const s = (off) =>
      String.fromCharCode(b[off], b[off + 1], b[off + 2], b[off + 3]);
    return b.length >= 12 && s(0) === "RIFF" && s(8) === "WEBP";
  }
  return false;
}

// 128-bit hex id — randomUUID() only carries 122 random bits
function hex16() {
  return [...crypto.getRandomValues(new Uint8Array(16))]
    .map((x) => x.toString(16).padStart(2, "0"))
    .join("");
}

// Display-ad slot — hidden until a network is approved. Paste the
// snippet below and flip the flag; CSP already whitelists AdSense.
const ADS_ENABLED = false;
const AD_SNIPPET = "";

// Bump on every deploy that changes behavior — /healthz reports it, so
// a smoke test can confirm the live worker is the one CI just deployed.
const VERSION = "2026.12.1";

// Structured operational log line. Never include IPs (PII), share ids in
// full (they are unguessable-capability tokens), delete keys, or URL
// fragments — route names and coarse counts only.
function oplog(event, fields) {
  console.log(JSON.stringify({ v: 1, event, ...fields }));
}

// Cap on keys one cron run walks. Runs overlap the next day if the
// backlog is bigger; bounding the walk keeps a run inside the cron time
// slice instead of dying mid-cursor with no log trail.
const CRON_KEY_BUDGET = 2000;

export default {
  async fetch(req, env, ctx) {
    const started = Date.now();
    const reqid = crypto.randomUUID().slice(0, 8);
    const res = await route(req, env, ctx);
    // The route table knows the path shape; log the shape, not the id.
    const route_name = routeName(req, new URL(req.url));
    oplog("req", {
      reqid,
      route: route_name,
      method: req.method,
      status: res.status,
      ms: Date.now() - started,
      ...(res.status === 429 ? { rate_limited: true } : {}),
    });
    return res;
  },

  // Daily cron: delete shares nobody has requested in RETENTION_S,
  // blob and meta together. KV list is cursor-paginated. Per-key failures
  // are counted, not swallowed: a run that half-fails must be visible in
  // Workers Logs, because silent drift is how orphaned R2 blobs are born.
  async scheduled(_event, env, ctx) {
    const cutoff = Date.now() / 1000 - RETENTION_S;
    const stats = { scanned: 0, deleted: 0, errors: 0, truncated: false };
    const jobs = [];
    let cursor;
    do {
      const page = await env.SHARE.list({ prefix: "meta:", cursor, limit: 512 });
      for (const k of page.keys) {
        if (stats.scanned >= CRON_KEY_BUDGET) {
          stats.truncated = true;
          break;
        }
        stats.scanned += 1;
        jobs.push(
          env.SHARE.get(k.name)
            .then((v) => (v ? JSON.parse(v) : null))
            .then(async (m) => {
              if (!m || (m.last_access ?? m.created ?? 0) > cutoff) return;
              await Promise.all([
                env.BLOB.delete(`shares/${k.name.slice(5)}.${m.ext}`),
                env.SHARE.delete(k.name),
              ]);
              stats.deleted += 1;
            })
            .catch(() => {
              stats.errors += 1;
            }),
        );
      }
      if (stats.truncated) break;
      cursor = page.list_complete ? undefined : page.cursor;
    } while (cursor);
    // Await inline rather than ctx.waitUntil: the summary log line must
    // carry real counts, and the key budget keeps the run inside the
    // cron time slice anyway.
    await Promise.all(jobs);
    oplog("cron_sweep", stats);
  },
};

/// Fetch routing, split from the observability wrapper.
async function route(req, env, ctx) {
  const url = new URL(req.url);
  if (req.method === "POST" && url.pathname === "/u") return upload(req, env, ctx, url);
  if (req.method === "DELETE") {
    const id = parseShareId(url);
    if (id) return revoke(req, id, env, url);
  }
  const raw = parseRawPath(url);
  if (raw && req.method === "GET") return serveRaw(req, raw, env, ctx);
  if (req.method === "GET" && parsePagePath(url)) {
    return servePage(url, env, ctx);
  }
  if (url.pathname === "/healthz") {
    // Binding availability without internal state: a missing binding is a
    // deploy-time misconfiguration this endpoint exists to surface.
    const ok = Boolean(env.SHARE && env.BLOB);
    return Response.json(
      { status: ok ? "ok" : "degraded", version: VERSION, bindings: { kv: Boolean(env.SHARE), r2: Boolean(env.BLOB) } },
      { status: ok ? 200 : 503 },
    );
  }
  if (req.method === "GET" && url.pathname === "/d.js") {
    return new Response(DECRYPT_JS, {
      headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "public, max-age=86400" },
    });
  }
  return new Response("not found", { status: 404 });
}

/// Coarse route shape for logs — never the share id itself.
function routeName(req, url) {
  if (url.pathname === "/u") return "upload";
  if (url.pathname === "/healthz") return "healthz";
  if (url.pathname === "/d.js") return "decrypt_js";
  if (parseRawPath(url)) return req.method === "DELETE" ? "revoke" : "raw";
  if (parseShareId(url) && req.method === "DELETE") return "revoke";
  if (parsePagePath(url)) return "page";
  return "other";
}

// /s/<32-hex>.<webp|png> — the raw image route
function parseRawPath(url) {
  const m = /^\/s\/([a-f0-9]{32})\.(webp|png|bin)$/.exec(url.pathname);
  return m && { id: m[1], ext: m[2] };
}

// either form of a share path, for revoke
function parseShareId(url) {
  const m = /^\/s\/([a-f0-9]{32})(?:\.(?:webp|png))?$/.exec(url.pathname);
  return m && m[1];
}

// /s/<32-hex> — the landing-page route
function parsePagePath(url) {
  return /^\/s\/[a-f0-9]{32}$/.test(url.pathname);
}

const metaKey = (id) => `meta:${id}`;
const blobKey = (id, ext) => `shares/${id}.${ext}`;

async function sha256hex(text) {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(text)
  );
  return [...new Uint8Array(digest)]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

async function upload(req, env, ctx, url) {
  const ct = (req.headers.get("content-type") || "").split(";")[0].trim();
  const enc = url.searchParams.get("enc") === "1";
  const ext = enc ? (ct === ENC_CT ? "bin" : null) : TYPES[ct];
  if (!ext) {
    return err(415, enc ? "encrypted uploads are octet-stream" : "image/webp or image/png only");
  }
  if (Number(req.headers.get("content-length") || 0) > MAX_BYTES) {
    return err(413, "too large");
  }
  const ip = req.headers.get("cf-connecting-ip") || "unknown";
  // Atomic per-IP limit when the ratelimit binding is bound (see
  // wrangler.toml) — the KV counter races under parallel uploads.
  if (env.RATE_LIMIT) {
    const { success } = await env.RATE_LIMIT.limit({ key: ip });
    if (!success) return err(429, "daily share limit reached");
  } else {
    const rk = `rl:${ip}:${new Date().toISOString().slice(0, 10)}`;
    const n = Number((await env.SHARE.get(rk)) || 0);
    if (n >= RATE_PER_DAY) return err(429, "daily share limit reached");
    ctx.waitUntil(env.SHARE.put(rk, String(n + 1), { expirationTtl: 2 * 86400 }));
  }
  const bk = `rlb:${ip}:${new Date().toISOString().slice(0, 10)}`;
  const bytes = Number((await env.SHARE.get(bk)) || 0);
  if (bytes > BYTES_PER_DAY) return err(429, "daily share bytes reached");

  const body = await req.arrayBuffer();
  if (!body.byteLength || body.byteLength > MAX_BYTES) return err(413, "bad size");
  // ciphertext has no magic bytes — only plaintext uploads are sniffed
  if (!enc && !hasMagic(ct, body)) return err(415, `payload is not ${ct}`);
  const id = hex16();
  const deleteKey = hex16();
  const now = Math.floor(Date.now() / 1000);
  // Client-chosen lifetime (1h/1d/7d/…), hard-capped at the meta TTL;
  // burn links additionally die on their first successful read.
  const ttl = Math.min(
    Math.max(0, parseInt(url.searchParams.get("ttl") || "0", 10) || 0),
    META_TTL_S,
  );

  await env.BLOB.put(blobKey(id, ext), body, {
    httpMetadata: { contentType: ct },
  });
  await env.SHARE.put(
    metaKey(id),
    JSON.stringify({
      ext,
      dk: await sha256hex(deleteKey),
      created: now,
      last_access: now,
      hits: 0,
      ...(enc ? { enc: true } : {}),
      ...(url.searchParams.get("pw") === "1" ? { pw: true } : {}),
      ...(url.searchParams.get("burn") === "1" ? { burn: true } : {}),
      ...(ttl > 0 ? { exp: now + ttl } : {}),
    }),
    { expirationTtl: META_TTL_S },
  );
  ctx.waitUntil(
    env.SHARE.put(bk, String(bytes + body.byteLength), { expirationTtl: 2 * 86400 }),
  );
  return Response.json({
    url: `${url.origin}/s/${id}`,
    delete_key: deleteKey,
    expires_in: ttl > 0 ? ttl : RETENTION_S,
    // hard ceiling (meta TTL / R2 lifecycle): a frequently-viewed link
    // outlives expires_in, so the client must keep its delete key
    // until this stamp — not until created + RETENTION_S
    hard_expires_at: now + META_TTL_S,
  });
}

/// Bump meta.last_access/hits — throttled to one KV write per
/// ACCESS_FLUSH_S per object, always off the response path.
function touch(env, ctx, id, meta) {
  const now = Math.floor(Date.now() / 1000);
  if (now - (meta.last_access ?? 0) < ACCESS_FLUSH_S) return;
  meta.last_access = now;
  meta.hits = (meta.hits ?? 0) + 1;
  ctx.waitUntil(env.SHARE.put(metaKey(id), JSON.stringify(meta), { expirationTtl: META_TTL_S }));
}

/// Raw bytes for og:image, embeds and the download button.
async function serveRaw(req, { id, ext }, env, ctx) {
  const meta = await env.SHARE.get(metaKey(id)).then((v) => v && JSON.parse(v));
  if (!meta) return new Response("gone", { status: 404 });
  if (expired(env, ctx, id, meta)) {
    return new Response("gone", { status: 410 });
  }
  const obj = await env.BLOB.get(blobKey(id, ext));
  if (!obj) return new Response("gone", { status: 404 });
  // Burn after reading: the body is already in memory, so deleting
  // first guarantees a second GET answers 404. Two concurrent reads
  // can both win the race (KV is not atomic) — a Durable Object would
  // be needed to serialize them; noted follow-up.
  if (meta.burn) {
    const body = await obj.arrayBuffer();
    ctx.waitUntil(drop(env, id, meta));
    return new Response(body, {
      headers: {
        "content-type": meta.enc ? ENC_CT : `image/${ext}`,
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
      },
    });
  }
  // Revoke must actually take effect: private + short-lived with an
  // ETag, so unfurler/proxy caches can't serve a revoked image for a
  // day after the user killed it.
  if (req.headers.get("if-none-match") === obj.httpEtag) {
    return new Response(null, { status: 304 });
  }
  touch(env, ctx, id, meta);
  return new Response(obj.body, {
    headers: {
      "content-type": meta.enc ? ENC_CT : `image/${ext}`,
      "cache-control": "private, max-age=300",
      etag: obj.httpEtag,
      "x-content-type-options": "nosniff",
    },
  });
}

/// True when meta.exp has passed — the share is dropped on the way out.
function expired(env, ctx, id, meta) {
  if (!meta.exp || meta.exp > Math.floor(Date.now() / 1000)) return false;
  ctx.waitUntil(drop(env, id, meta));
  return true;
}

/// Delete blob + meta (expiry and burn paths).
async function drop(env, id, meta) {
  await Promise.all([
    env.BLOB.delete(blobKey(id, meta.ext)),
    env.SHARE.delete(metaKey(id)),
  ]);
}

/// The landing page — static shell around the raw image URL. CSP
/// keeps uploaded content out of the page's script context; the ad
/// slot is inert until ADS_ENABLED.
async function servePage(url, env, ctx) {
  const id = url.pathname.slice(3);
  const meta = await env.SHARE.get(metaKey(id)).then((v) => v && JSON.parse(v));
  if (!meta) return new Response("gone", { status: 404 });
  if (expired(env, ctx, id, meta)) {
    return new Response("gone", { status: 410 });
  }
  touch(env, ctx, id, meta);
  return meta.enc ? pageEnc(url, id, meta) : page(url, id, meta.ext);
}

/// The E2EE landing page: no og:image (there is no plaintext to show),
/// the decrypt script comes from same-origin /d.js, and the image is
/// filled in from a blob: URL after WebCrypto decryption.
function pageEnc(url, id, meta) {
  const note = meta.burn
    ? "This capture self-destructs after one view"
    : meta.exp
      ? `Expires ${new Date(meta.exp * 1000).toUTCString()}`
      : "Encrypted end-to-end";
  const html = `<!doctype html>
<html lang="en"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Quickshort capture</title>
<meta property="og:type" content="website">
<meta property="og:title" content="Quickshort encrypted capture">
<style>
  *{box-sizing:border-box;margin:0}
  body{min-height:100vh;display:flex;flex-direction:column;background:#0d0f13;color:#d6dae1;font:14px/1.5 system-ui,sans-serif}
  header{display:flex;align-items:center;gap:10px;padding:14px 22px;border-bottom:1px solid #22262e}
  header b{font-size:15px;letter-spacing:.2px}
  header .tag{font-size:12px;color:#8b93a1}
  main{flex:1;display:flex;flex-direction:column;align-items:center;justify-content:center;padding:28px 22px;gap:22px}
  img{display:none;max-width:100%;max-height:72vh;border-radius:10px;box-shadow:0 8px 40px #000c}
  .actions{display:flex;gap:12px}
  .btn{padding:9px 18px;border-radius:8px;text-decoration:none;font-weight:600;font-size:13px}
  .btn.primary{background:#3b82f6;color:#fff}
  #st{color:#8b93a1}
  footer{padding:14px 22px;border-top:1px solid #22262e;color:#8b93a1;font-size:12px;display:flex;justify-content:space-between}
  footer a{color:#8b93a1}
</style></head>
<body>
<header><b>Quickshort</b><span class="tag">end-to-end encrypted</span></header>
<main>
  <p id="st">Preparing…</p>
  <img id="im" alt="Shared screenshot">
  <div class="actions">
    <a id="dl" class="btn primary" download="capture.webp" hidden>Download</a>
    <a class="btn ghost" style="border:1px solid #2c313b;color:#aeb6c2" href="https://2tsoftwareapp.github.io/quickshort/">Get Quickshort</a>
  </div>
</main>
<footer><span>${note}</span><a href="https://2tsoftwareapp.github.io/quickshort/privacy.html">Privacy</a></footer>
<script src="/d.js" defer></script>
</body></html>`;
  // The decrypt script is a first-party file (script-src 'self');
  // blob: covers only the decrypted image.
  const csp =
    "default-src 'none'; img-src 'self' blob:; style-src 'unsafe-inline'; script-src 'self'; connect-src 'self'";
  return new Response(html, {
    headers: {
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": csp,
      "cache-control": "no-cache",
      "x-content-type-options": "nosniff",
    },
  });
}

function page(url, id, ext) {
  const raw = `${url.origin}/s/${id}.${ext}`;
  const html = `<!doctype html>
<html lang="en"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Quickshort capture</title>
<meta property="og:type" content="website">
<meta property="og:title" content="Quickshort capture">
<meta property="og:image" content="${raw}">
<meta name="twitter:card" content="summary_large_image">
<style>
  *{box-sizing:border-box;margin:0}
  body{min-height:100vh;display:flex;flex-direction:column;background:#0d0f13;color:#d6dae1;font:14px/1.5 system-ui,sans-serif}
  header{display:flex;align-items:center;gap:10px;padding:14px 22px;border-bottom:1px solid #22262e}
  header b{font-size:15px;letter-spacing:.2px}
  header .tag{font-size:12px;color:#8b93a1}
  main{flex:1;display:flex;flex-direction:column;align-items:center;justify-content:center;padding:28px 22px;gap:22px}
  figure{max-width:min(100%,1200px)}
  img{display:block;max-width:100%;max-height:72vh;border-radius:10px;box-shadow:0 8px 40px #000c}
  .actions{display:flex;gap:12px}
  .btn{padding:9px 18px;border-radius:8px;text-decoration:none;font-weight:600;font-size:13px}
  .btn.primary{background:#3b82f6;color:#fff}
  .btn.ghost{border:1px solid #2c313b;color:#aeb6c2}
  .ad{width:min(100%,728px);min-height:90px;display:flex;align-items:center;justify-content:center;border:1px dashed #2c313b;border-radius:10px;color:#5c6472;font-size:12px}
  footer{padding:14px 22px;border-top:1px solid #22262e;color:#8b93a1;font-size:12px;display:flex;justify-content:space-between}
  footer a{color:#8b93a1}
</style></head>
<body>
<header><b>Quickshort</b><span class="tag">shared capture</span></header>
<main>
  <figure><img src="${raw}" alt="Shared screenshot"></figure>
  <div class="actions">
    <a class="btn primary" href="${raw}" download>Download</a>
    <a class="btn ghost" href="https://2tsoftwareapp.github.io/quickshort/">Get Quickshort</a>
  </div>
  <div class="ad">${ADS_ENABLED ? AD_SNIPPET : "Made with Quickshort — pixel-perfect capture, markup and share"}</div>
</main>
<footer><span>Expires 30 days after last view</span><a href="https://2tsoftwareapp.github.io/quickshort/privacy.html">Privacy</a></footer>
</body></html>`;
  // img-src self + object-src none: uploaded bytes render but can
  // never execute in this page's context. AdSense domains join the
  // allowlist only when the slot is actually enabled.
  const csp =
    "default-src 'none'; img-src 'self'; style-src 'unsafe-inline';" +
    (ADS_ENABLED
      ? " script-src https://pagead2.googlesyndication.com https://*.googlesyndication.com; frame-src https://googleads.g.doubleclick.net https://*.googlesyndication.com;"
      : " script-src 'none';");
  return new Response(html, {
    headers: {
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": csp,
      "cache-control": "no-cache",
      "x-content-type-options": "nosniff",
    },
  });
}

async function revoke(req, id, env, url) {
  const key = req.headers.get("x-delete-key") || "";
  if (!/^[a-f0-9]{32}$/.test(key)) return err(403, "bad delete key");
  const meta = await env.SHARE.get(metaKey(id)).then((v) => v && JSON.parse(v));
  if (!meta) return new Response("gone", { status: 404 });
  if ((await sha256hex(key)) !== meta.dk) return err(403, "bad delete key");
  // the stored extension, not the one in the request, names the blob.
  // Also drop the edge-cached page + raw responses — a cached copy
  // serving for a day is not a revoke the user can see.
  const rawUrl = new URL(`/s/${id}.${meta.ext}`, url.origin).toString();
  const pageUrl = new URL(`/s/${id}`, url.origin).toString();
  await Promise.all([
    env.BLOB.delete(blobKey(id, meta.ext)),
    env.SHARE.delete(metaKey(id)),
    globalThis.caches?.default?.delete(rawUrl),
    globalThis.caches?.default?.delete(pageUrl),
  ]);
  return Response.json({ ok: true });
}

// /d.js — the E2EE landing page's decryptor. The key is read from the
// URL fragment (never sent here): `#k=` carries a raw AES-256-GCM key,
// `#w=` carries salt ‖ wrap-nonce ‖ wrapped-key behind a PBKDF2 password.
const DECRYPT_JS = `(async () => {
  const id = location.pathname.split("/").pop();
  const h = location.hash.slice(1);
  const b64 = (s) =>
    Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
  const st = document.getElementById("st");
  const img = document.getElementById("im");
  const dl = document.getElementById("dl");
  const say = (t) => { st.textContent = t; };
  try {
    say("Fetching…");
    const res = await fetch("/s/" + id + ".bin");
    if (!res.ok) {
      say(res.status === 410 || res.status === 404
        ? "Gone — the link expired, was revoked, or was already viewed."
        : "Could not load the capture.");
      return;
    }
    const buf = new Uint8Array(await res.arrayBuffer());
    let key;
    if (h.startsWith("k=")) {
      key = await crypto.subtle.importKey("raw", b64(h.slice(2)), "AES-GCM", false, ["decrypt"]);
    } else if (h.startsWith("w=")) {
      const w = b64(h.slice(2));
      const pw = prompt("This capture is password protected:");
      if (pw == null) { say("Cancelled."); return; }
      const km = await crypto.subtle.importKey("raw", new TextEncoder().encode(pw), "PBKDF2", false, ["deriveKey"]);
      const kek = await crypto.subtle.deriveKey(
        { name: "PBKDF2", salt: w.slice(0, 16), iterations: 100000, hash: "SHA-256" },
        km, { name: "AES-GCM", length: 256 }, false, ["decrypt"]);
      key = await crypto.subtle.importKey(
        "raw",
        await crypto.subtle.decrypt({ name: "AES-GCM", iv: w.slice(16, 28) }, kek, w.slice(28)),
        "AES-GCM", false, ["decrypt"]);
    } else {
      say("Open the full share link — the key after # is missing.");
      return;
    }
    say("Decrypting…");
    const pt = await crypto.subtle.decrypt({ name: "AES-GCM", iv: buf.slice(0, 12) }, key, buf.slice(12));
    const url = URL.createObjectURL(new Blob([pt], { type: "image/webp" }));
    img.src = url;
    img.style.display = "block";
    dl.href = url;
    dl.hidden = false;
    say("");
  } catch (e) {
    say("Wrong password or damaged link.");
  }
})();
`;

function err(status, msg) {
  return Response.json({ error: msg }, { status });
}
