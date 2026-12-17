// Quickshort feedback relay — bug reports and feature requests.
//
// The app POSTs diagnostics here and the landing-page form POSTs
// feature requests; the worker files the issue on GitHub with a token
// held server-side, so users never need a GitHub login and the issue
// lands on the repo under the owner's account.
//
// Deploy:
//   cd relay/report
//   npx wrangler login
//   npx wrangler secret put GITHUB_TOKEN   # fine-grained PAT, repo=quickshort, Issues:rw
//   npx wrangler deploy

const REPO = "2tsoftwareapp/quickshort";
const MAX_FIELD = 30000;
const ALLOW_ORIGIN = "https://2tsoftwareapp.github.io";
export const RATE_PER_DAY = 10;
const CONTACT_TTL_S = 90 * 86400;

const str = (v, max) => (typeof v === "string" ? v.slice(0, max) : "");

const cors = (res) => {
  res.headers.set("Access-Control-Allow-Origin", ALLOW_ORIGIN);
  res.headers.set("Access-Control-Allow-Methods", "POST, OPTIONS");
  res.headers.set("Access-Control-Allow-Headers", "Content-Type");
  return res;
};

// Paths in diagnostics often contain the operating-system user name. The
// public issue only needs the shape of the path, not the account name.
export function redactHomePaths(text) {
  return text
    .replace(/\/home\/[^/\s`"')]+/g, "~")
    .replace(/\/Users\/[^/\s`"')]+/g, "~")
    .replace(/\b[A-Za-z]:\\Users\\[^\\\s`"')]+/gi, "~");
}

// The endpoint is unauthenticated, so even note/diagnostic text can carry
// somebody else's PII. Redact common direct identifiers before publication;
// keeping the exact shape of every international phone format is less
// important than not publishing one.
export function redactPii(text) {
  const withoutPaths = redactHomePaths(text).replace(
    /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g,
    "[redacted email]"
  );
  return withoutPaths.replace(/\+?\d[\d .()-]{7,}\d/g, (candidate) => {
    const digits = candidate.replace(/\D/g, "");
    return digits.length >= 9 && digits.length <= 15
      ? "[redacted phone]"
      : candidate;
  });
}

// User-controlled Markdown/HTML must not render in a public issue. A dynamic
// fence one character longer than every backtick run in the input keeps the
// content readable while making nested fences, images, HTML and mentions inert.
export function codeBlock(text) {
  const normalized = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  let longest = 0;
  for (const match of normalized.matchAll(/`+/g)) {
    longest = Math.max(longest, match[0].length);
  }
  const fence = "`".repeat(Math.max(3, longest + 1));
  return `${fence}\n${normalized}\n${fence}`;
}

// Mentions in a title are outside the body code block, so ASCII @ cannot be
// preserved there. Full-width ＠ remains readable without notifying anyone.
export function safeTitle(text, max = 160) {
  return redactPii(str(text, max))
    .replace(/@/g, "＠")
    .replace(/[\r\n]+/g, " ")
    .trim();
}

function contactNote(contact) {
  return contact ? " · contact stored privately in the relay" : "";
}

// Validate one request and turn it into the public issue payload. `contact`
// is returned separately because it must never enter `title` or `body`.
export function buildIssue(data) {
  if (str(data.type, 20) === "supporter") {
    // donor self-submit after a VietQR transfer — lands as an issue
    // the maintainer confirms against the bank record, then the name
    // is added to docs/supporters.json which the site renders.
    const name = redactPii(str(data.name, 80).trim());
    const contact = str(data.contact, 200).trim();
    if (!name) {
      return { error: "missing name" };
    }
    return {
      title: safeTitle(`Supporter: ${name}`),
      body: `Name for the thanks wall:\n\n${codeBlock(name)}\n\n---\n_Donated via VietQR_${contactNote(contact)}`,
      labels: ["supporter"],
      contact,
      contactKind: "supporter",
    };
  }

  if (str(data.type, 20) === "feature") {
    const featureTitle = redactPii(str(data.title, 120).trim());
    const note = redactPii(str(data.note, 8000).trim());
    const contact = str(data.contact, 200).trim();
    if (!featureTitle || !note) {
      return { error: "missing title/note" };
    }
    return {
      title: safeTitle(`Feature: ${featureTitle}`),
      body: `## Feature request\n\n${codeBlock(note)}\n\n---\n_Submitted via quickshort feedback form_${contactNote(contact)}`,
      labels: ["enhancement", "user-request"],
      contact,
      contactKind: "feature",
    };
  }

  const version = safeTitle(str(data.version, 40), 40);
  const os = safeTitle(str(data.os, 120), 120);
  const note = redactPii(str(data.note, 4000));
  const diagnostics = redactPii(str(data.diagnostics, MAX_FIELD));
  if (!version || !diagnostics) {
    return { error: "missing version/diagnostics" };
  }
  const sections = [];
  if (note.trim()) {
    sections.push(`## Report\n\n${codeBlock(note)}`);
  }
  sections.push(`## Diagnostics\n\n${codeBlock(diagnostics)}`);
  return {
    title: safeTitle(`User report — v${version} (${os || "unknown OS"})`),
    body: sections.join("\n\n"),
    labels: ["bug", "user-report"],
    contact: "",
    contactKind: "bug",
  };
}

// One Durable Object per client IP. Unlike KV, the transactional read+write
// is atomic, so concurrent requests cannot all pass the same count check.
export class ReportRateLimiter {
  constructor(state) {
    this.state = state;
  }

  async fetch(req) {
    if (req.method !== "POST") {
      return new Response("POST only", { status: 405 });
    }
    const today = new Date().toISOString().slice(0, 10);
    const allowed = await this.state.storage.transaction(async (txn) => {
      const current = (await txn.get("daily")) || {};
      const count = current.day === today ? Number(current.count) || 0 : 0;
      if (count >= RATE_PER_DAY) {
        return false;
      }
      await txn.put("daily", { day: today, count: count + 1 });
      return true;
    });
    return Response.json({ allowed }, { status: allowed ? 200 : 429 });
  }
}

async function overLimit(env, ip) {
  const id = env.REPORT_LIMITER.idFromName(ip);
  const limiter = env.REPORT_LIMITER.get(id);
  const res = await limiter.fetch(
    new Request("https://report-rate-limiter.internal/", { method: "POST" })
  );
  if (res.status === 429) {
    return true;
  }
  if (!res.ok) {
    throw new Error(`rate limiter answered ${res.status}`);
  }
  return false;
}

function storeContact(env, ctx, issueNumber, kind, contact) {
  const record = JSON.stringify({
    kind,
    contact,
    created_at: new Date().toISOString(),
  });
  ctx.waitUntil(
    env.REPORT_STORE.put(`contact:${issueNumber}`, record, {
      expirationTtl: CONTACT_TTL_S,
    }).catch((e) => console.error("contact store failed", e))
  );
}

export default {
  async fetch(req, env, ctx) {
    if (req.method === "OPTIONS") {
      return cors(new Response(null, { status: 204 }));
    }
    if (req.method !== "POST") {
      return cors(new Response("POST only", { status: 405 }));
    }
    let data;
    try {
      data = await req.json();
    } catch {
      return cors(new Response("expected json", { status: 400 }));
    }

    const draft = buildIssue(data);
    if (draft.error) {
      return cors(new Response(draft.error, { status: 400 }));
    }

    const ip = req.headers.get("cf-connecting-ip") || "unknown";
    try {
      if (await overLimit(env, ip)) {
        return cors(new Response("daily report limit reached", { status: 429 }));
      }
    } catch (e) {
      console.error("rate limiter failed", e);
      return cors(new Response("rate limiter unavailable", { status: 500 }));
    }

    const gh = await fetch(`https://api.github.com/repos/${REPO}/issues`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${env.GITHUB_TOKEN}`,
        Accept: "application/vnd.github+json",
        "Content-Type": "application/json",
        "User-Agent": "quickshort-report-relay",
      },
      body: JSON.stringify({
        title: draft.title,
        body: draft.body,
        labels: draft.labels,
      }),
    });
    if (!gh.ok) {
      const detail = await gh.text();
      console.error("github issue create failed", gh.status, detail.slice(0, 500));
      return cors(new Response("could not file report", { status: 502 }));
    }
    const issue = await gh.json();
    if (draft.contact && Number.isInteger(issue.number)) {
      storeContact(env, ctx, issue.number, draft.contactKind, draft.contact);
    }
    return cors(Response.json({ ok: true, url: issue.html_url }));
  },
};
