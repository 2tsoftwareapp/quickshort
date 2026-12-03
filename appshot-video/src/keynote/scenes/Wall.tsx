import React from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame } from "remotion";
import { EASE, K, lerp, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { MARKUP_DONE } from "../kit/capture";
import { GradText, Sfx, Stage } from "../kit/motion";
import { CaptureCard } from "./common";

// A tilted, endlessly scrolling wall of marked-up captures of every kind —
// "this is what your screenshots look like now" — that collapses into a dot,
// and the dot becomes the tray icon the next scene picks up.
export const WALL_BEATS = 8;

const CW = 440;
const CH = 290;
const GAP = 40;
const COLS = 8;
const ROWS = 7;

const Badge: React.FC<{ n: number; x: number; y: number }> = ({ n, x, y }) => (
  <div style={{ position: "absolute", left: x, top: y, width: 30, height: 30, borderRadius: 15, background: K.mark, color: "#fff", fontSize: 17, fontWeight: 800, display: "flex", alignItems: "center", justifyContent: "center", boxShadow: "0 3px 8px rgba(255,59,48,.35)" }}>
    {n}
  </div>
);
const RedBox: React.FC<{ x: number; y: number; w: number; h: number }> = ({ x, y, w, h }) => (
  <div style={{ position: "absolute", left: x, top: y, width: w, height: h, border: `3.5px solid ${K.mark}`, borderRadius: 8 }} />
);
const RedArrow: React.FC<{ x0: number; y0: number; x1: number; y1: number }> = ({ x0, y0, x1, y1 }) => {
  const a = Math.atan2(y1 - y0, x1 - x0);
  const h = (d: number) => `${x1 - 16 * Math.cos(a + d)},${y1 - 16 * Math.sin(a + d)}`;
  return (
    <svg style={{ position: "absolute", inset: 0, overflow: "visible" }} width={CW} height={CH}>
      <line x1={x0} y1={y0} x2={x1} y2={y1} stroke={K.mark} strokeWidth={4.5} strokeLinecap="round" />
      <polyline points={`${h(0.5)} ${x1},${y1} ${h(-0.5)}`} fill="none" stroke={K.mark} strokeWidth={4.5} strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
};
const Bar: React.FC<{ w: number | string; c: string; h?: number; mt?: number; ml?: number }> = ({ w, c, h = 10, mt = 12, ml = 0 }) => (
  <div style={{ width: w, height: h, borderRadius: h / 2, background: c, marginTop: mt, marginLeft: ml }} />
);

/** Six kinds of capture, each with its own annotation. */
const MiniShot: React.FC<{ v: number }> = ({ v }) => {
  const frame: React.CSSProperties = { position: "relative", width: CW, height: CH, borderRadius: 16, overflow: "hidden", boxShadow: K.shadowSm };
  switch (v) {
    case 0:
      return (
        <div style={frame}>
          <CaptureCard s={MARKUP_DONE} width={CW} radius={0} />
        </div>
      );
    case 1: // code
      return (
        <div style={{ ...frame, background: "#1B1E27", padding: "26px 28px", boxSizing: "border-box" }}>
          {[["60%", "#7AA2FF"], ["44%", "#9AA4B8"], ["72%", "#3FBF8F"], ["38%", "#E5A55B"], ["66%", "#9AA4B8"], ["50%", "#7AA2FF"], ["30%", "#3FBF8F"]].map(([w, c], i) => (
            <Bar key={i} w={w} c={c} mt={i ? 18 : 0} ml={(i % 3) * 22} h={11} />
          ))}
          <RedBox x={16} y={76} w={330} h={36} />
          <Badge n={1} x={352} y={78} />
        </div>
      );
    case 2: // chat
      return (
        <div style={{ ...frame, background: "#fff", padding: 22, boxSizing: "border-box" }}>
          {[
            { me: false, w: 230 },
            { me: true, w: 180 },
            { me: false, w: 260 },
            { me: true, w: 140 },
          ].map((b, i) => (
            <div key={i} style={{ display: "flex", justifyContent: b.me ? "flex-end" : "flex-start", marginTop: i ? 14 : 0 }}>
              <div style={{ width: b.w, height: 42, borderRadius: 21, background: b.me ? K.brand : "#EEF1F6" }} />
            </div>
          ))}
          <RedArrow x0={330} y0={240} x1={262} y1={140} />
        </div>
      );
    case 3: // doc
      return (
        <div style={{ ...frame, background: "#fff", padding: "28px 30px", boxSizing: "border-box" }}>
          <Bar w="58%" c={K.ink} h={16} mt={0} />
          {["94%", "88%", "91%", "62%", "90%", "84%"].map((w, i) => (
            <Bar key={i} w={w} c="#E3E7EE" mt={i ? 14 : 24} />
          ))}
          <div style={{ position: "absolute", left: 26, top: 116, width: 250, height: 18, background: "rgba(255,214,10,.55)", borderRadius: 4 }} />
          <div style={{ position: "absolute", right: 26, top: 210, fontSize: 22, fontWeight: 800, color: K.mark }}>fix this ↑</div>
        </div>
      );
    case 4: // terminal
      return (
        <div style={{ ...frame, background: "#0B0D12", padding: "24px 26px", boxSizing: "border-box" }}>
          <div style={{ display: "flex", gap: 8, marginBottom: 18 }}>
            {["#FF5F57", "#FEBC2E", "#28C840"].map((c) => (
              <div key={c} style={{ width: 12, height: 12, borderRadius: 6, background: c }} />
            ))}
          </div>
          {[["40%", "#3FBF8F"], ["70%", "#C8CDD8"], ["56%", "#C8CDD8"], ["80%", "#C8CDD8"], ["34%", "#3FBF8F"]].map(([w, c], i) => (
            <Bar key={i} w={w} c={c} mt={i ? 16 : 0} h={10} />
          ))}
          <div style={{ position: "absolute", left: 22, top: 122, width: 300, height: 34, borderRadius: 6, border: "2px dashed rgba(255,255,255,.55)", backdropFilter: "blur(6px)", background: "rgba(255,255,255,.12)" }} />
        </div>
      );
    default: // design
      return (
        <div style={{ ...frame, background: "linear-gradient(135deg,#6E7BFF 0%,#3AC8F5 55%,#B7F0FF 100%)" }}>
          <div style={{ position: "absolute", left: 40, top: 46, width: 170, height: 170, borderRadius: 40, background: "rgba(255,255,255,.85)" }} />
          <div style={{ position: "absolute", left: 240, top: 70, width: 150, height: 22, borderRadius: 11, background: "rgba(255,255,255,.9)" }} />
          <div style={{ position: "absolute", left: 240, top: 110, width: 110, height: 16, borderRadius: 8, background: "rgba(255,255,255,.7)" }} />
          <div style={{ position: "absolute", left: 240, top: 168, width: 130, height: 44, borderRadius: 12, background: "#0F1729" }} />
          <Badge n={1} x={194} y={30} />
          <Badge n={2} x={364} y={156} />
        </div>
      );
  }
};

export const Wall: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();

  const scroll = f * 2.6;
  const collapse = prog(f, B(4.4), B(5.6), EASE);
  const dot = pop(f, B(5.3), 260, 14);
  const toIcon = prog(f, B(6), B(7), EASE);
  const text = pop(f, B(0.7), 170, 17);
  const textOut = prog(f, B(4.2), B(4.8));

  const wallW = COLS * (CW + GAP);
  const wallH = ROWS * (CH + GAP);

  return (
    <Stage>
      {/* the wall */}
      <AbsoluteFill style={{ perspective: 1900, opacity: 1 - prog(f, B(5), B(5.7)) }}>
        <div
          style={{
            position: "absolute",
            left: 960 - wallW / 2,
            top: 540 - wallH / 2,
            width: wallW,
            height: wallH,
            transformStyle: "preserve-3d",
            transform: `rotateX(${lerp(34, 18, collapse)}deg) rotateZ(${lerp(-13, -4, collapse)}deg) scale(${lerp(1, 0.22, collapse)}) translateY(${lerp(-scroll + 160, 0, collapse)}px)`,
            filter: `blur(${collapse * 6}px)`,
          }}
        >
          {Array.from({ length: ROWS * COLS }, (_, i) => {
            const r = Math.floor(i / COLS);
            const c = i % COLS;
            const v = (r * 2 + c * 5) % 6;
            const enter = pop(f, (r + c) * 1.2, 120, 16);
            return (
              <div
                key={i}
                style={{
                  position: "absolute",
                  left: c * (CW + GAP) + (r % 2 ? (CW + GAP) / 2 : 0),
                  top: r * (CH + GAP),
                  transform: `translateZ(${(1 - enter) * -400}px)`,
                  opacity: Math.min(1, enter * 1.4),
                }}
              >
                <MiniShot v={v} />
              </div>
            );
          })}
        </div>
      </AbsoluteFill>

      {/* centre veil + statement */}
      <AbsoluteFill
        style={{
          background: "radial-gradient(760px 340px at 50% 50%, rgba(242,244,248,.96) 0%, rgba(242,244,248,.82) 45%, rgba(242,244,248,0) 100%)",
          opacity: 1 - textOut,
        }}
      />
      <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", opacity: Math.min(1, text * 1.4) * (1 - textOut) }}>
        <div style={{ textAlign: "center", fontSize: 104, fontWeight: 800, letterSpacing: "-0.045em", lineHeight: 1.04, transform: `translateY(${(1 - text) * 30}px) scale(${lerp(0.96, 1, text)})` }}>
          {copy.wall[0]}
          <br />
          <GradText>{copy.wall[1]}</GradText>
        </div>
      </AbsoluteFill>

      {/* dot → tray icon (handed to the Tray scene at this size and spot) */}
      {f >= B(5.3) && (
        <AbsoluteFill style={{ alignItems: "center", justifyContent: "center" }}>
          <div style={{ position: "relative", width: lerp(30, 58, toIcon), height: lerp(30, 58, toIcon), transform: `scale(${dot})` }}>
            <div style={{ position: "absolute", inset: 0, borderRadius: lerp(15, 13, toIcon), background: "#0B0C0F", opacity: 1 - toIcon }} />
            <Img src={staticFile("icon.png")} style={{ position: "absolute", inset: 0, width: "100%", height: "100%", borderRadius: 13, opacity: toIcon }} />
          </div>
        </AbsoluteFill>
      )}
      <Sfx at={B(5.3)} name="pop" volume={0.45} />
    </Stage>
  );
};
