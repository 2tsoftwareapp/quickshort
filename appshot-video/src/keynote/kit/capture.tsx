import React from "react";
import { K, lerp } from "../core";

// The "captured" content: a 1200×750 dashboard the episode marks up.
// Every coordinate the annotations use lives in PAGE below, so the page and
// its markup can never drift apart.
export const PAGE = {
  w: 1200,
  h: 750,
  kpi: (i: number) => ({ x: 48 + i * 384, y: 172, w: 336, h: 124 }),
  chart: { x: 48, y: 328, w: 720, h: 370 },
  bars: [120, 150, 135, 180, 170, 200, 190, 215, 250, 205, 185, 230],
  bar: (i: number, h: number) => ({ x: 84 + i * 55, y: 660 - h, w: 34, h }),
  panel: { x: 800, y: 328, w: 352, h: 370 },
  row: (i: number) => ({ x: 824, y: 384 + i * 78 + 20, w: 304, h: 38 }),
  button: { x: 824, y: 624, w: 304, h: 44 },
  // markup targets
  rect: { x0: 36, y0: 162, x1: 396, y1: 306 },
  arrow: { x0: 742, y0: 366, x1: 560, y1: 404 },
  steps: [
    { x: 800, y: 423 },
    { x: 800, y: 501 },
    { x: 800, y: 646 },
  ],
  text: { x: 100, y: 384, value: "September promo spike" },
  blur: { x0: 818, y0: 476, x1: 1134, y1: 526 },
} as const;

// Page copy. The OCR sweep walks the title, then each KPI's label and value.
const TITLE = "Q3 Revenue Report";
const KPIS = [
  { label: "Revenue", value: "$2.4M", delta: "+12.4%" },
  { label: "Orders", value: "18,240", delta: "+8.1%" },
  { label: "New customers", value: "3,105", delta: "+5.7%" },
];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const words = (t: string) => t.split(" ").length;
/** Number of words the OCR sweep highlights (shown in the OCR badge). */
export const OCR_WORD_COUNT = words(TITLE) + KPIS.reduce((n, k) => n + words(k.label) + words(k.value), 0);

/** Words that light up one-by-one when `ocr` runs 0→1. */
const OcrText: React.FC<{ text: string; ocr: number; offset: number; total: number }> = ({ text, ocr, offset, total }) => (
  <>
    {text.split(" ").map((w, i) => {
      const at = (offset + i) / (total + 1);
      const on = Math.min(1, Math.max(0, (ocr - at) * 10));
      return (
        <span key={i} style={{ background: `rgba(22,104,255,${0.18 * on})`, boxShadow: on ? `0 0 0 2px rgba(22,104,255,${0.55 * on})` : undefined, borderRadius: 3 }}>
          {w}
          {i < text.split(" ").length - 1 ? " " : ""}
        </span>
      );
    })}
  </>
);

export const MockPage: React.FC<{ blur?: number; ocr?: number }> = ({ blur = 0, ocr = 0 }) => {
  const ocrTotal = OCR_WORD_COUNT;
  const kpiOffset = KPIS.map((_, i) => words(TITLE) + KPIS.slice(0, i).reduce((n, k) => n + words(k.label) + words(k.value), 0));
  const box: React.CSSProperties = { position: "absolute", background: "#fff", borderRadius: 16, border: `1px solid ${K.line}`, boxShadow: "0 1px 2px rgba(15,23,41,.04)" };
  const { chart, panel, button } = PAGE;
  return (
    <div style={{ position: "relative", width: PAGE.w, height: PAGE.h, background: "#F7F8FB", color: K.ink, overflow: "hidden" }}>
      {/* nav */}
      <div style={{ position: "absolute", left: 0, top: 0, right: 0, height: 60, background: "#fff", borderBottom: `1px solid ${K.line}`, display: "flex", alignItems: "center", padding: "0 48px", gap: 28, fontSize: 15, color: K.inkSoft, fontWeight: 500 }}>
        <div style={{ width: 26, height: 26, borderRadius: 8, background: K.brandGrad }} />
        <b style={{ color: K.ink, fontSize: 17 }}>ShopNow</b>
        <span style={{ color: K.ink }}>Overview</span>
        <span>Orders</span>
        <span>Customers</span>
        <span>Settings</span>
        <div style={{ marginLeft: "auto", width: 32, height: 32, borderRadius: 16, background: "linear-gradient(135deg,#FFB86B,#FF6B8B)" }} />
      </div>
      {/* title */}
      <div style={{ position: "absolute", left: 48, top: 86, fontSize: 30, fontWeight: 750, letterSpacing: "-0.02em" }}>
        <OcrText text={TITLE} ocr={ocr} offset={0} total={ocrTotal} />
      </div>
      <div style={{ position: "absolute", left: 48, top: 130, fontSize: 15, color: K.inkSoft }}>Updated Dec 2 · All regions</div>
      {/* KPIs */}
      {KPIS.map((k, i) => {
        const r = PAGE.kpi(i);
        return (
          <div key={i} style={{ ...box, left: r.x, top: r.y, width: r.w, height: r.h, padding: "20px 24px", boxSizing: "border-box" }}>
            <div style={{ fontSize: 15, color: K.inkSoft, fontWeight: 500 }}>
              <OcrText text={k.label} ocr={ocr} offset={kpiOffset[i]} total={ocrTotal} />
            </div>
            <div style={{ display: "flex", alignItems: "baseline", gap: 12, marginTop: 10 }}>
              <div style={{ fontSize: 36, fontWeight: 750, letterSpacing: "-0.02em" }}>
                <OcrText text={k.value} ocr={ocr} offset={kpiOffset[i] + k.label.split(" ").length} total={ocrTotal} />
              </div>
              <div style={{ fontSize: 14, fontWeight: 650, color: K.good, background: "#E8F7EE", padding: "3px 8px", borderRadius: 999 }}>{k.delta}</div>
            </div>
          </div>
        );
      })}
      {/* chart */}
      <div style={{ ...box, left: chart.x, top: chart.y, width: chart.w, height: chart.h }}>
        <div style={{ position: "absolute", left: 24, top: 20, fontSize: 18, fontWeight: 700 }}>Monthly revenue</div>
        <div style={{ position: "absolute", right: 24, top: 22, fontSize: 13, color: K.inkSoft }}>In $K</div>
      </div>
      {PAGE.bars.map((h, i) => {
        const b = PAGE.bar(i, h);
        return (
          <React.Fragment key={i}>
            <div style={{ position: "absolute", left: b.x, top: b.y, width: b.w, height: b.h, borderRadius: "8px 8px 3px 3px", background: i === 8 ? K.brandGrad : "#C9DAFB" }} />
            <div style={{ position: "absolute", left: b.x - 6, top: 668, width: b.w + 12, textAlign: "center", fontSize: 12, color: K.inkFaint }}>{MONTHS[i]}</div>
          </React.Fragment>
        );
      })}
      {/* API panel */}
      <div style={{ ...box, left: panel.x, top: panel.y, width: panel.w, height: panel.h }}>
        <div style={{ position: "absolute", left: 24, top: 20, fontSize: 18, fontWeight: 700 }}>API connection</div>
      </div>
      {[
        { label: "Endpoint", value: "api.shopnow.io/v2" },
        { label: "API key", value: "sk_live_51Hx9aQ…f9Q2" },
        { label: "Webhook", value: "● Active" },
      ].map((r, i) => {
        const b = PAGE.row(i);
        const isKey = i === 1;
        return (
          <React.Fragment key={i}>
            <div style={{ position: "absolute", left: b.x, top: b.y - 20, fontSize: 13, color: K.inkSoft, fontWeight: 500 }}>{r.label}</div>
            <div style={{ position: "absolute", left: b.x, top: b.y, width: b.w, height: b.h, borderRadius: 9, background: "#F3F5F9", border: `1px solid ${K.line}`, display: "flex", alignItems: "center", padding: "0 12px", boxSizing: "border-box", fontSize: 15, fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace", color: i === 2 ? K.good : K.ink, overflow: "hidden" }}>
              <span style={{ filter: isKey && blur > 0 ? `blur(${blur * 7}px)` : undefined, clipPath: undefined }}>{r.value}</span>
            </div>
          </React.Fragment>
        );
      })}
      <div style={{ position: "absolute", left: button.x, top: button.y, width: button.w, height: button.h, borderRadius: 10, background: K.brand, color: "#fff", display: "flex", alignItems: "center", justifyContent: "center", fontSize: 16, fontWeight: 650 }}>Save settings</div>
      <div style={{ position: "absolute", left: 48, top: 716, fontSize: 13, color: K.inkFaint }}>Source: sales system · Dec 2, 2026</div>
    </div>
  );
};

// ── Markup layer: Quickshort-style annotations, each driven 0→1 ──────────
export type MarkupState = { rect: number; arrow: number; steps: [number, number, number]; text: number; blur: number; caret?: boolean };
export const MARKUP_DONE: MarkupState = { rect: 1, arrow: 1, steps: [1, 1, 1], text: 1, blur: 1 };
export const MARKUP_NONE: MarkupState = { rect: 0, arrow: 0, steps: [0, 0, 0], text: 0, blur: 0 };

export const MarkupLayer: React.FC<{ s: MarkupState }> = ({ s }) => {
  const { rect, arrow, steps, text, blur } = PAGE;
  const rx1 = lerp(rect.x0, rect.x1, s.rect);
  const ry1 = lerp(rect.y0, rect.y1, s.rect);
  const ax = lerp(arrow.x0, arrow.x1, s.arrow);
  const ay = lerp(arrow.y0, arrow.y1, s.arrow);
  const ang = Math.atan2(arrow.y1 - arrow.y0, arrow.x1 - arrow.x0);
  const head = (d: number, da: number) => `${ax - Math.cos(ang + da) * d},${ay - Math.sin(ang + da) * d}`;
  const shown = Math.round(text.value.length * s.text);
  const bx1 = lerp(blur.x0, blur.x1, s.blur);
  return (
    <div style={{ position: "absolute", inset: 0, pointerEvents: "none" }}>
      <svg width={PAGE.w} height={PAGE.h} style={{ position: "absolute", inset: 0, overflow: "visible" }}>
        {s.rect > 0.01 && <rect x={rect.x0} y={rect.y0} width={rx1 - rect.x0} height={ry1 - rect.y0} rx={10} fill="none" stroke={K.mark} strokeWidth={5} />}
        {s.arrow > 0.02 && (
          <g stroke={K.mark} strokeWidth={7} strokeLinecap="round" strokeLinejoin="round" fill="none">
            <line x1={arrow.x0} y1={arrow.y0} x2={ax} y2={ay} />
            <polyline points={`${head(26, 0.5)} ${ax},${ay} ${head(26, -0.5)}`} />
          </g>
        )}
        {s.blur > 0.01 && <rect x={blur.x0} y={blur.y0} width={bx1 - blur.x0} height={blur.y1 - blur.y0} rx={8} fill="rgba(22,104,255,0.06)" stroke={K.brand} strokeWidth={2} strokeDasharray="7 6" />}
      </svg>
      {steps.map((p, i) => {
        const v = s.steps[i];
        if (v <= 0.01) return null;
        return (
          <div key={i} style={{ position: "absolute", left: p.x - 20, top: p.y - 20, width: 40, height: 40, borderRadius: 20, background: K.mark, color: "#fff", fontSize: 21, fontWeight: 800, display: "flex", alignItems: "center", justifyContent: "center", boxShadow: "0 4px 10px rgba(255,59,48,.35), 0 0 0 3px #fff", transform: `scale(${v})` }}>
            {i + 1}
          </div>
        );
      })}
      {s.text > 0 && (
        <div style={{ position: "absolute", left: text.x, top: text.y, fontSize: 28, fontWeight: 750, color: K.mark, whiteSpace: "nowrap", letterSpacing: "-0.01em" }}>
          {text.value.slice(0, shown)}
          {s.caret && <span style={{ display: "inline-block", width: 3, height: 30, marginLeft: 2, background: K.mark, verticalAlign: "-5px" }} />}
        </div>
      )}
    </div>
  );
};

export const AnnotatedPage: React.FC<{ s: MarkupState; ocr?: number }> = ({ s, ocr = 0 }) => (
  <div style={{ position: "relative", width: PAGE.w, height: PAGE.h }}>
    <MockPage blur={s.blur} ocr={ocr} />
    <MarkupLayer s={s} />
  </div>
);

// ── Overlay toolbar (dark HUD, Quickshort main row) ──────────────────────
const ico = (d: React.ReactNode) => (
  <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round">
    {d}
  </svg>
);
export const TOOLS = ["rect", "arrow", "steps", "text", "blur"] as const;
const ICONS: React.ReactNode[] = [
  ico(<rect x="4.5" y="6" width="15" height="12" rx="2.5" />),
  ico(<path d="M5 19 L18.5 5.5 M10 5.5 H18.5 V14" />),
  ico(<><circle cx="12" cy="12" r="8" /><path d="M11 9 L12.5 8 V16" /></>),
  ico(<path d="M6 6.5 H18 M12 6.5 V18.5" />),
  ico(<><rect x="4.5" y="4.5" width="6.5" height="6.5" rx="1" /><rect x="13" y="4.5" width="6.5" height="6.5" rx="1" /><rect x="4.5" y="13" width="6.5" height="6.5" rx="1" /><rect x="13" y="13" width="6.5" height="6.5" rx="1" /></>),
  ico(<path d="M6 12 h.01 M12 12 h.01 M18 12 h.01" strokeWidth={3.2} />),
  "div",
  ico(<path d="M9 6 L4.5 10.5 L9 15 M4.5 10.5 H14 a5 5 0 0 1 0 10 H11" />),
  ico(<path d="M15 6 L19.5 10.5 L15 15 M19.5 10.5 H10 a5 5 0 0 0 0 10 H13" />),
  "div",
  ico(<path d="M12 4.5 V15 M7.5 10.5 L12 15 L16.5 10.5 M5 19.5 H19" />),
  ico(<><rect x="8.5" y="8.5" width="11" height="11" rx="2" /><path d="M15.5 8.5 V6.5 a2 2 0 0 0 -2 -2 H6.5 a2 2 0 0 0 -2 2 V13.5 a2 2 0 0 0 2 2 H8.5" /></>),
];
const BTN = 50;
const GAP = 6;
const DIV = 14;
const xs: number[] = [];
{
  let x = 8;
  for (const it of ICONS) {
    if (it === "div") {
      x += DIV;
      continue;
    }
    xs.push(x);
    x += BTN + GAP;
  }
}
export const TOOLBAR_W = xs[xs.length - 1] + BTN + 8;

/** `active` may be fractional so the highlight slides between tools. */
export const OverlayToolbar: React.FC<{ active: number; show?: number }> = ({ active, show = 1 }) => {
  const i0 = Math.floor(active);
  const t = active - i0;
  const hx = lerp(xs[Math.max(0, i0)] ?? 0, xs[Math.min(xs.length - 1, i0 + 1)] ?? 0, t);
  let n = 0;
  return (
    <div style={{ position: "relative", width: TOOLBAR_W, height: BTN + 16, borderRadius: 999, background: "rgba(28,29,33,0.94)", border: "1px solid rgba(255,255,255,.08)", boxShadow: "0 18px 40px rgba(10,15,30,.35)", opacity: show, transform: `translateY(${(1 - show) * 20}px) scale(${lerp(0.9, 1, show)})` }}>
      {active >= 0 && <div style={{ position: "absolute", left: hx, top: 8, width: BTN, height: BTN, borderRadius: 25, background: K.brand }} />}
      {ICONS.map((it, i) => {
        if (it === "div") {
          const x = xs[n] - DIV / 2 - GAP / 2;
          return <div key={i} style={{ position: "absolute", left: x, top: 20, width: 1, height: 26, background: "rgba(255,255,255,.14)" }} />;
        }
        const x = xs[n++];
        return (
          <div key={i} style={{ position: "absolute", left: x, top: 8, width: BTN, height: BTN, display: "flex", alignItems: "center", justifyContent: "center" }}>
            {it}
          </div>
        );
      })}
    </div>
  );
};
