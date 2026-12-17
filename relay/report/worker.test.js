import assert from "node:assert/strict";
import test from "node:test";
import worker, {
  RATE_PER_DAY,
  ReportRateLimiter,
  buildIssue,
  codeBlock,
  redactPii,
  safeTitle,
} from "./worker.js";

test("redactPii removes direct identifiers and user names from home paths", () => {
  const input = [
    "mail alice@example.com",
    "phone +84 912 345 678",
    "linux /home/alice/Pictures/shot.png",
    "mac /Users/bob/Library/shot.png",
    "win C:\\Users\\carol\\Documents\\shot.png",
  ].join("\n");
  const out = redactPii(input);

  assert.equal(out.includes("alice@example.com"), false);
  assert.equal(out.includes("+84 912 345 678"), false);
  assert.equal(out.includes("/home/alice"), false);
  assert.equal(out.includes("/Users/bob"), false);
  assert.equal(out.includes("C:\\Users\\carol"), false);
  assert.match(out, /\[redacted email\]/);
  assert.match(out, /\[redacted phone\]/);
  assert.match(out, /~\/Pictures\/shot\.png/);
  assert.match(out, /~\/Library\/shot\.png/);
  assert.match(out, /~\\Documents\\shot\.png/);
});

test("codeBlock uses a fence longer than every backtick run in the input", () => {
  const payload = "```\n@user ![](https://evil/pixel) <script>\n````";
  const block = codeBlock(payload);
  const lines = block.split("\n");

  assert.equal(lines[0].length >= payload.match(/`+/g).at(-1).length + 1, true);
  assert.equal(lines.at(-1), lines[0]);
  assert.equal(lines[0].length >= 3, true);
  assert.equal(block.includes(payload), true);
});

test("safeTitle neutralizes mentions and redacts PII", () => {
  const title = safeTitle("hello @alice from alice@example.com\nnext");

  assert.equal(title.includes("@alice"), false);
  assert.equal(title.includes("alice@example.com"), false);
  assert.equal(title.includes("＠alice"), true);
  assert.equal(title.includes("\n"), false);
});

test("feature issue keeps contact and user markdown out of the public body", () => {
  const draft = buildIssue({
    type: "feature",
    title: "mention @alice",
    note: "call +84 912 345 678\n```\n![](https://evil/pixel)",
    contact: "alice@example.com",
  });

  assert.equal(draft.error, undefined);
  assert.equal(draft.contact, "alice@example.com");
  assert.equal(draft.body.includes("alice@example.com"), false);
  assert.equal(draft.body.includes("+84 912 345 678"), false);
  assert.equal(draft.body.includes("contact stored privately"), true);
  assert.equal(draft.title.includes("@alice"), false);
  assert.match(draft.body, /^## Feature request\n\n`{3,}\n/m);
});

test("bug diagnostics are redacted before publication", () => {
  const draft = buildIssue({
    version: "1.2.3",
    os: "linux x86_64",
    diagnostics: "Save dir: `/home/alice/Pictures` mail bob@example.com",
  });

  assert.equal(draft.error, undefined);
  assert.equal(draft.body.includes("/home/alice"), false);
  assert.equal(draft.body.includes("bob@example.com"), false);
  assert.equal(draft.body.includes("~/Pictures"), true);
});

class SerializedStorage {
  constructor() {
    this.data = new Map();
    this.tail = Promise.resolve();
  }

  transaction(fn) {
    const run = this.tail.then(() => fn(this));
    this.tail = run.then(
      () => {},
      () => {}
    );
    return run;
  }

  async get(key) {
    return this.data.get(key);
  }

  async put(key, value) {
    this.data.set(key, value);
  }
}

test("twenty parallel requests allow at most the daily quota", async () => {
  const storage = new SerializedStorage();
  const limiter = new ReportRateLimiter({ storage });
  const responses = await Promise.all(
    Array.from({ length: 20 }, () =>
      limiter.fetch(new Request("https://limiter.test/", { method: "POST" }))
    )
  );

  assert.equal(responses.filter((r) => r.status === 200).length, RATE_PER_DAY);
  assert.equal(responses.filter((r) => r.status === 429).length, 20 - RATE_PER_DAY);
});

function fakeEnv() {
  const puts = [];
  return {
    puts,
    env: {
      GITHUB_TOKEN: "test-token",
      REPORT_LIMITER: {
        idFromName: (name) => ({ name }),
        get: () => ({
          fetch: async () => Response.json({ allowed: true }, { status: 200 }),
        }),
      },
      REPORT_STORE: {
        put: async (key, value, options) => {
          puts.push({ key, value, options });
        },
      },
    },
  };
}

test("worker stores contact privately and sends no raw GitHub details back", async () => {
  const { env, puts } = fakeEnv();
  let githubPayload;
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async (_url, options) => {
    githubPayload = JSON.parse(options.body);
    return Response.json(
      { number: 123, html_url: "https://github.com/example/issues/123" },
      { status: 201 }
    );
  };
  try {
    const waits = [];
    const req = new Request("https://relay.test/", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "cf-connecting-ip": "203.0.113.1",
      },
      body: JSON.stringify({
        type: "feature",
        title: "hello",
        note: "note",
        contact: "alice@example.com",
      }),
    });
    const res = await worker.fetch(req, env, { waitUntil: (p) => waits.push(p) });
    await Promise.all(waits);

    assert.equal(res.status, 200);
    assert.equal(githubPayload.body.includes("alice@example.com"), false);
    assert.equal(puts.length, 1);
    assert.equal(puts[0].key, "contact:123");
    assert.equal(JSON.parse(puts[0].value).contact, "alice@example.com");
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("github failure response is generic", async () => {
  const { env } = fakeEnv();
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("secret upstream detail", { status: 422 });
  try {
    const req = new Request("https://relay.test/", {
      method: "POST",
      body: JSON.stringify({ version: "1.2.3", diagnostics: "diagnostics" }),
    });
    const res = await worker.fetch(req, env, { waitUntil: () => {} });

    assert.equal(res.status, 502);
    assert.equal(await res.text(), "could not file report");
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("twenty parallel relay requests file at most the daily quota", async () => {
  const storage = new SerializedStorage();
  const limiter = new ReportRateLimiter({ storage });
  const env = {
    GITHUB_TOKEN: "test-token",
    REPORT_LIMITER: {
      idFromName: (name) => name,
      get: () => limiter,
    },
    REPORT_STORE: { put: async () => {} },
  };
  let githubCalls = 0;
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => {
    githubCalls += 1;
    return Response.json(
      { number: githubCalls, html_url: `https://github.com/example/issues/${githubCalls}` },
      { status: 201 }
    );
  };
  try {
    const responses = await Promise.all(
      Array.from({ length: 20 }, () =>
        worker.fetch(
          new Request("https://relay.test/", {
            method: "POST",
            headers: { "cf-connecting-ip": "203.0.113.1" },
            body: JSON.stringify({ version: "1.2.3", diagnostics: "diagnostics" }),
          }),
          env,
          { waitUntil: () => {} }
        )
      )
    );

    assert.equal(responses.filter((r) => r.status === 200).length, RATE_PER_DAY);
    assert.equal(responses.filter((r) => r.status === 429).length, 20 - RATE_PER_DAY);
    assert.equal(githubCalls, RATE_PER_DAY);
  } finally {
    globalThis.fetch = originalFetch;
  }
});
