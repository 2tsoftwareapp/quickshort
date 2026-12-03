import React from "react";
import { AbsoluteFill, Sequence, useCurrentFrame } from "remotion";
import { EASE, K, lerp, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { MARKUP_DONE, MARKUP_NONE, OCR_WORD_COUNT } from "../kit/capture";
import { Wallpaper } from "../kit/devices";
import { CaptionPill, Cursor, Keycap, Stage } from "../kit/motion";
import { CaptureCard } from "./common";

// "Collector" montage: each clip plays big, then shrinks into a corner while
// the next one plays; at the end all clips regroup into a labelled grid.
const CW = 1600;
const CH = 900;
const CLIP_BEATS = 4;
const CORNERS = [
  { x: 210, y: 130 },
  { x: 1710, y: 130 },
  { x: 210, y: 950 },
  { x: 1710, y: 950 },
];
const GRID = [
  { x: 600, y: 270 },
  { x: 1320, y: 270 },
  { x: 600, y: 690 },
  { x: 1320, y: 690 },
];
const CORNER_S = 0.2;
const GRID_S = 0.4;

export const SHARE_BEATS = CLIP_BEATS * 4 + 6;

const ClipFrame: React.FC<{ children: React.ReactNode }> = ({ children }) => (
  <div style={{ position: "relative", width: CW, height: CH, borderRadius: 28, overflow: "hidden", boxShadow: K.shadow, background: "#DDE7F7" }}>
    <Wallpaper w={CW} h={CH} />
    {children}
  </div>
);

// ── clip 1: Enter → saved + copied ───────────────────────────────────────
const SaveCopy: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const k = prog(f, B(1.1), B(2), EASE);
  const toast = pop(f, B(1.7));
  return (
    <ClipFrame>
      <div style={{ position: "absolute", left: lerp(290, 1196, k), top: lerp(110, 704, k), transform: `scale(${lerp(1, 0.17, k)})`, transformOrigin: "0 0", opacity: 1 - prog(f, B(1.8), B(2.1)) }}>
        <CaptureCard s={MARKUP_DONE} width={1020} />
      </div>
      {f < B(1.4) && (
        <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", opacity: 1 - prog(f, B(1), B(1.3)) }}>
          <Keycap label="↵ Enter" at={B(0.2)} pressAt={B(0.8)} size={110} />
        </AbsoluteFill>
      )}
      <div style={{ position: "absolute", right: 60, bottom: 60, width: 520, height: 128, borderRadius: 22, background: "rgba(255,255,255,.97)", boxShadow: K.shadow, display: "flex", alignItems: "center", gap: 20, padding: 18, boxSizing: "border-box", opacity: Math.min(1, toast * 1.3), transform: `translateY(${(1 - toast) * 30}px)` }}>
        <div style={{ width: 150, height: 92, borderRadius: 10, overflow: "hidden", flexShrink: 0 }}>
          <CaptureCard s={MARKUP_DONE} width={150} radius={0} />
        </div>
        <div style={{ fontSize: 20, lineHeight: 1.45 }}>
          <div style={{ fontWeight: 700 }}>Saved quickshort-1790946886.png</div>
          <div style={{ color: K.good, fontWeight: 650 }}>✓ Copied to clipboard</div>
        </div>
      </div>
      <PasteChat />
    </ClipFrame>
  );
};

/** "Copied" pays off: a chat window slides in and ⌘V drops the shot into it. */
const PasteChat: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const win = pop(f, B(2.1), 170, 18);
  const shot = pop(f, B(3), 230, 15);
  if (f < B(2.1)) return null;
  const bubble = (w: number, me = false, mt = 16) => (
    <div style={{ display: "flex", justifyContent: me ? "flex-end" : "flex-start", marginTop: mt }}>
      <div style={{ width: w, height: 44, borderRadius: 22, background: me ? K.brand : "#EEF1F6" }} />
    </div>
  );
  return (
    <div
      style={{
        position: "absolute",
        left: 160,
        top: 96,
        width: 860,
        height: 680,
        borderRadius: 24,
        background: "#fff",
        boxShadow: K.shadow,
        overflow: "hidden",
        opacity: Math.min(1, win * 1.4),
        transform: `translateY(${(1 - win) * 80}px) scale(${lerp(0.94, 1, win)})`,
      }}
    >
      <div style={{ height: 64, display: "flex", alignItems: "center", gap: 12, padding: "0 26px", borderBottom: `1px solid ${K.line}`, fontSize: 24, fontWeight: 700 }}>
        <span style={{ color: K.inkFaint }}>#</span>design-review
      </div>
      <div style={{ padding: "22px 26px" }}>
        {bubble(320, false, 0)}
        {bubble(240)}
        {bubble(280, true)}
        <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 18 }}>
          <div style={{ borderRadius: 18, overflow: "hidden", border: `4px solid ${K.brand}`, opacity: Math.min(1, shot * 1.5), transform: `scale(${lerp(0.6, 1, shot)})`, transformOrigin: "100% 0" }}>
            <CaptureCard s={MARKUP_DONE} width={430} radius={0} />
          </div>
        </div>
      </div>
      <div style={{ position: "absolute", left: 26, right: 26, bottom: 22, height: 58, borderRadius: 16, border: `1px solid ${K.line}`, background: "#F7F8FB", display: "flex", alignItems: "center", padding: "0 20px", fontSize: 22, color: K.inkFaint }}>
        Message #design-review
      </div>
      <div style={{ position: "absolute", left: 60, bottom: 110 }}>
        {f < B(3.4) && <Keycap label="⌘ V" at={B(2.3)} pressAt={B(2.9)} size={84} />}
      </div>
    </div>
  );
};

// ── clip 2: upload → link copied ─────────────────────────────────────────
const ShareLink: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const pop1 = pop(f, B(0.2));
  const up = prog(f, B(0.5), B(1.8), EASE);
  const done = f >= B(2.2);
  return (
    <ClipFrame>
      <div style={{ position: "absolute", left: 120, top: 210 }}>
        <CaptureCard s={MARKUP_DONE} width={720} />
      </div>
      <div style={{ position: "absolute", left: 900, top: 270, width: 600, borderRadius: 24, background: "#fff", boxShadow: K.shadow, padding: 34, boxSizing: "border-box", opacity: Math.min(1, pop1 * 1.3), transform: `scale(${lerp(0.9, 1, pop1)})` }}>
        <div style={{ fontSize: 30, fontWeight: 750 }}>Share capture</div>
        <div style={{ fontSize: 18, color: K.inkSoft, marginTop: 6 }}>quickshort-1790946886.webp · 182 KB</div>
        <div style={{ height: 10, borderRadius: 5, background: "#E8EDF6", marginTop: 26, overflow: "hidden" }}>
          <div style={{ width: `${up * 100}%`, height: "100%", background: K.brandGrad }} />
        </div>
        <div style={{ display: "flex", gap: 12, marginTop: 24, opacity: prog(f, B(1.6), B(2)) }}>
          <div style={{ flex: 1, height: 58, borderRadius: 14, background: "#F3F5F9", border: `1px solid ${K.line}`, display: "flex", alignItems: "center", padding: "0 18px", fontSize: 21, fontWeight: 600, color: K.brand }}>{copy.shareLink}</div>
          <div style={{ width: 150, height: 58, borderRadius: 14, background: done ? K.good : K.brand, color: "#fff", display: "flex", alignItems: "center", justifyContent: "center", fontSize: 20, fontWeight: 700 }}>{done ? "✓ Copied" : "Copy"}</div>
        </div>
        <div style={{ fontSize: 16, color: K.inkFaint, marginTop: 16 }}>Expires after 30 days without views</div>
      </div>
      <Cursor hideBefore={B(1.2)} keys={[{ f: B(1.2), x: 1350, y: 700 }, { f: B(2.1), x: 1420, y: 490, click: true }, { f: B(3.6), x: 1440, y: 560 }]} />
    </ClipFrame>
  );
};

// ── clip 3: word-level OCR ───────────────────────────────────────────────
const Ocr: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const ocr = prog(f, B(0.4), B(2.8), (x) => x);
  const chip = pop(f, B(2.7));
  return (
    <ClipFrame>
      <div style={{ position: "absolute", left: 290, top: 110 }}>
        <CaptureCard s={MARKUP_NONE} width={1020} ocr={ocr} />
      </div>
      <div style={{ position: "absolute", left: 0, right: 0, top: 50, display: "flex", justifyContent: "center", opacity: Math.min(1, chip * 1.3), transform: `translateY(${(1 - chip) * -16}px)` }}>
        <div style={{ padding: "12px 24px", borderRadius: 999, background: "rgba(28,29,33,.92)", color: "#fff", fontSize: 22, fontWeight: 600 }}>
          <span style={{ color: "#7FB0FF" }}>{OCR_WORD_COUNT} words</span> recognized · searchable & copyable
        </div>
      </div>
    </ClipFrame>
  );
};

// ── clip 4: pin above every window ───────────────────────────────────────
const Pin: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const p = pop(f, B(0.5), 150, 13);
  const drift = prog(f, B(1.2), B(3.4), EASE);
  return (
    <ClipFrame>
      {/* background windows */}
      <div style={{ position: "absolute", left: 110, top: 130, width: 860, height: 560, borderRadius: 16, background: "#1E2129", boxShadow: K.shadow, padding: 30, boxSizing: "border-box" }}>
        {[70, 52, 84, 40, 66, 58, 76, 30, 62].map((wd, i) => (
          <div key={i} style={{ width: `${wd}%`, height: 14, borderRadius: 7, marginBottom: 26, marginLeft: (i % 3) * 30, background: ["#5B8CFF", "#9AA4B8", "#3FBF8F"][i % 3], opacity: 0.6 }} />
        ))}
      </div>
      <div style={{ position: "absolute", left: 560, top: 300, width: 820, height: 500, borderRadius: 16, background: "#fff", boxShadow: K.shadow }}>
        <div style={{ height: 40, background: "#F6F7FA", borderBottom: `1px solid ${K.line}`, borderRadius: "16px 16px 0 0" }} />
        {/* a doc being written next to the pinned reference */}
        <div style={{ padding: "34px 44px" }}>
          <div style={{ width: "46%", height: 22, borderRadius: 6, background: K.ink, opacity: 0.85, marginBottom: 28 }} />
          {[92, 86, 95, 60, 0, 88, 90, 72, 0, 80, 66].map((wd, i) => (
            <div key={i} style={{ width: `${wd}%`, height: wd ? 12 : 10, borderRadius: 6, marginBottom: 16, background: K.line }} />
          ))}
        </div>
      </div>
      {/* pinned capture */}
      <div style={{ position: "absolute", left: lerp(1090, 1040, drift), top: lerp(90, 120, drift), transform: `scale(${lerp(0.6, 1, p)}) rotate(${lerp(-6, -2, p)}deg)`, opacity: Math.min(1, p * 1.4), transformOrigin: "50% 50%" }}>
        <div style={{ borderRadius: 16, boxShadow: `0 0 0 4px rgba(22,104,255,.55), 0 30px 70px rgba(10,30,80,.35)` }}>
          <CaptureCard s={MARKUP_DONE} width={430} radius={14} />
        </div>
        <div style={{ position: "absolute", right: -16, top: -16, width: 44, height: 44, borderRadius: 22, background: K.brand, display: "flex", alignItems: "center", justifyContent: "center", boxShadow: K.shadowSm }}>
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth={2.2} strokeLinecap="round" strokeLinejoin="round"><path d="M9 4h6l-1 5 4 4H6l4-4z M12 13v7" /></svg>
        </div>
      </div>
      <Cursor hideBefore={B(1)} keys={[{ f: B(1), x: 1300, y: 330 }, { f: B(1.2), x: 1250, y: 290, click: true }, { f: B(3.4), x: 1200, y: 320 }]} />
    </ClipFrame>
  );
};

const CLIPS = [SaveCopy, ShareLink, Ocr, Pin];

export const Share: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const D = B(CLIP_BEATS);
  const R = D * CLIPS.length;
  const end = B(SHARE_BEATS);
  return (
    <Stage>
      {CLIPS.map((Clip, i) => {
        const start = i * D;
        if (f < start) return null;
        const enter = pop(f, start, 160, 16);
        const isLast = i === CLIPS.length - 1;
        const c = isLast ? 0 : prog(f, start + D - 2, start + D + 12, EASE);
        const g = prog(f, R + i * 2, R + i * 2 + B(1.3), EASE);
        const cx = lerp(lerp(960, CORNERS[i].x, c), GRID[i].x, g);
        const cy = lerp(lerp(540, CORNERS[i].y, c), GRID[i].y, g);
        const sc = lerp(lerp(lerp(0.92, 1, enter), CORNER_S, c), GRID_S, g);
        const label = prog(f, R + i * 2 + B(1), R + i * 2 + B(1.6));
        return (
          <React.Fragment key={i}>
            <div style={{ position: "absolute", left: cx - CW / 2, top: cy - CH / 2, width: CW, height: CH, transform: `scale(${sc})`, opacity: Math.min(1, enter * 1.5), zIndex: f < start + D ? 10 : 1 }}>
              <Sequence from={start} layout="none">
                <Clip />
              </Sequence>
            </div>
            {label > 0 && (
              <div style={{ position: "absolute", left: GRID[i].x - 300, width: 600, top: GRID[i].y + (CH * GRID_S) / 2 + 14, textAlign: "center", fontSize: 26, fontWeight: 650, opacity: label, transform: `translateY(${(1 - label) * 10}px)` }}>
                {copy.share[i].label}
              </div>
            )}
          </React.Fragment>
        );
      })}
      {copy.share.map((s, i) => (
        <CaptionPill key={i} text={s.caption[0]} accent={s.caption[1]} from={i * D + B(0.3)} to={(i + 1) * D} bottom={40} />
      ))}
      <CaptionPill text={copy.shareRecap[0]} accent={copy.shareRecap[1]} from={R + B(1.6)} to={end + 8} bottom={40} />
    </Stage>
  );
};
