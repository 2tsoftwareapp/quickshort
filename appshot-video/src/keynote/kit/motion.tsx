import React from "react";
import { AbsoluteFill, Audio, Img, Sequence, staticFile, useCurrentFrame } from "remotion";
import { H, K, Key, W, fontFamily, lerp, pop, prog, ROLL, track } from "../core";

// ── Ambient: slow drifting colour blobs so no backdrop is ever flat ───────
const BLOBS = [
  { x: 0.18, y: 0.22, r: 760, c: "22,104,255", sx: 0.011, sy: 0.008, ph: 0 },
  { x: 0.84, y: 0.3, r: 680, c: "0,200,240", sx: 0.009, sy: 0.012, ph: 2 },
  { x: 0.62, y: 0.88, r: 820, c: "122,92,255", sx: 0.007, sy: 0.01, ph: 4 },
];
export const Ambient: React.FC<{ strength?: number }> = ({ strength = 1 }) => {
  const f = useCurrentFrame();
  return (
    <AbsoluteFill style={{ pointerEvents: "none" }}>
      {BLOBS.map((b, i) => {
        const x = b.x * W + Math.sin(f * b.sx + b.ph) * 120;
        const y = b.y * H + Math.cos(f * b.sy + b.ph) * 90;
        return (
          <div
            key={i}
            style={{
              position: "absolute",
              left: x - b.r,
              top: y - b.r,
              width: b.r * 2,
              height: b.r * 2,
              borderRadius: "50%",
              background: `radial-gradient(closest-side, rgba(${b.c},${0.16 * strength}), rgba(${b.c},0))`,
            }}
          />
        );
      })}
    </AbsoluteFill>
  );
};

// ── Stage: the keynote backdrop every scene sits on (light, or night) ────
export const Stage: React.FC<{ children: React.ReactNode; dark?: boolean; ambient?: number }> = ({ children, dark = false, ambient }) => (
  <AbsoluteFill
    style={{
      fontFamily,
      color: dark ? K.nightInk : K.ink,
      background: dark
        ? `radial-gradient(1400px 900px at 50% 45%, #0C1220 0%, ${K.night} 70%)`
        : `radial-gradient(1200px 700px at 50% 40%, #FFFFFF 0%, ${K.bg} 70%)`,
      overflow: "hidden",
    }}
  >
    <Ambient strength={ambient ?? (dark ? 2.4 : 1)} />
    {children}
  </AbsoluteFill>
);

// ── Sound: a one-shot effect at frame `at` (scene-local) ─────────────────
export type SfxName = "click" | "key" | "whoosh" | "impact" | "pop" | "riser";
export const Sfx: React.FC<{ at: number; name: SfxName; volume?: number }> = ({ at, name, volume = 0.5 }) => (
  <Sequence from={Math.round(at)} durationInFrames={45} layout="none" name={`sfx:${name}`}>
    <Audio src={staticFile(`sfx/${name}.wav`)} volume={volume} />
  </Sequence>
);

/** Text filled with the brand gradient. */
export const GradText: React.FC<{ children: React.ReactNode; grad?: string; style?: React.CSSProperties }> = ({ children, grad = K.brandGrad, style }) => (
  <span style={{ background: grad, WebkitBackgroundClip: "text", backgroundClip: "text", color: "transparent", ...style }}>{children}</span>
);

// ── Camera: a virtual camera looking at a W×H world ──────────────────────
// x/y = world point at screen centre, s = zoom, rx/ry/rz = tilt in degrees.
export type Cam = { x: number; y: number; s: number; rx: number; ry: number; rz: number };
export const CAM0: Cam = { x: W / 2, y: H / 2, s: 1, rx: 0, ry: 0, rz: 0 };

export const useCam = (keys: Key<Cam>[]) => track(useCurrentFrame(), keys, CAM0);

export const Camera: React.FC<{ cam: Cam; children: React.ReactNode }> = ({ cam, children }) => (
  <AbsoluteFill style={{ perspective: 2400, perspectiveOrigin: "50% 50%" }}>
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: W,
        height: H,
        transformOrigin: "0 0",
        transformStyle: "preserve-3d",
        transform:
          `translate(${W / 2}px, ${H / 2}px) rotateX(${cam.rx}deg) rotateY(${cam.ry}deg) ` +
          `rotateZ(${cam.rz}deg) scale(${cam.s}) translate(${-cam.x}px, ${-cam.y}px)`,
      }}
    >
      {children}
    </div>
  </AbsoluteFill>
);

// ── CaptionPill: white pill, keyword in brand colour ─────────────────────
export const CaptionPill: React.FC<{
  text: string;
  accent?: string;
  from: number;
  to: number;
  bottom?: number;
  dark?: boolean;
}> = ({ text, accent, from, to, bottom = 70, dark = false }) => {
  const f = useCurrentFrame();
  if (f < from - 1 || f > to + 1) return null;
  const enter = pop(f, from, 190, 16, 0.6);
  const exit = prog(f, to - 8, to);
  const o = Math.min(1, enter * 1.4) * (1 - exit);
  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        right: 0,
        bottom,
        display: "flex",
        justifyContent: "center",
        opacity: o,
        transform: `translateY(${(1 - enter) * 18 - exit * 8}px) scale(${lerp(0.94, 1, enter)})`,
        filter: `blur(${(1 - Math.min(1, enter)) * 6}px)`,
      }}
    >
      <div
        style={{
          padding: "14px 30px",
          borderRadius: 999,
          background: dark ? "rgba(28,29,33,0.92)" : "rgba(255,255,255,0.96)",
          border: dark ? "1px solid rgba(255,255,255,0.08)" : `1px solid ${K.line}`,
          boxShadow: K.shadowSm,
          fontSize: 30,
          fontWeight: 600,
          letterSpacing: "-0.01em",
          color: dark ? "#F2F4F8" : K.ink,
          whiteSpace: "nowrap",
        }}
      >
        {text}
        {accent ? <span style={{ color: K.brand }}> {accent}</span> : null}
      </div>
    </div>
  );
};

// ── LogoLockup: icon + wordmark, wordmark wipes in ───────────────────────
export const LogoLockup: React.FC<{ size?: number; from?: number; wipe?: number; name?: string }> = ({
  size = 84,
  from = 0,
  wipe = 14,
  name = "Quickshort",
}) => {
  const f = useCurrentFrame();
  const icon = pop(f, from, 120, 13, 0.8);
  const word = prog(f, from + wipe * 0.6, from + wipe * 0.6 + wipe);
  return (
    <div style={{ display: "flex", alignItems: "center", gap: size * 0.26 }}>
      <Img
        src={staticFile("icon.png")}
        style={{
          width: size * 1.1,
          height: size * 1.1,
          opacity: Math.min(1, icon * 1.3),
          transform: `scale(${lerp(0.6, 1, icon)})`,
          filter: `blur(${(1 - Math.min(1, icon)) * 14}px) drop-shadow(0 10px 24px rgba(22,104,255,0.25))`,
        }}
      />
      <div
        style={{
          fontSize: size,
          fontWeight: 750,
          letterSpacing: "-0.035em",
          clipPath: `inset(-20% ${(1 - word) * 100}% -20% 0)`,
          transform: `translateX(${(1 - word) * -24}px)`,
          lineHeight: 1,
        }}
      >
        {name}
      </div>
    </div>
  );
};

// ── WordRoller: slot-machine list that lands on the last item ────────────
export const WordRoller: React.FC<{
  items: string[];
  from: number;
  dur: number;
  fontSize?: number;
  spreadFrom?: number; // frame where the landed word tracks out and fades
}> = ({ items, from, dur, fontSize = 64, spreadFrom }) => {
  const f = useCurrentFrame();
  const lh = fontSize * 1.18;
  const last = items.length - 1;
  const p = (fr: number) => lerp(0, last, prog(fr, from, from + dur, ROLL));
  const pos = p(f);
  const speed = Math.abs(p(f + 1) - p(f - 1)) / 2; // items per frame
  const blur = Math.min(9, speed * lh * 0.22);
  const appear = prog(f, from - 6, from + 6);
  const spread = spreadFrom === undefined ? 0 : prog(f, spreadFrom, spreadFrom + 14);
  return (
    <div style={{ position: "relative", height: lh * 5, width: 900, opacity: appear }}>
      {items.map((it, i) => {
        const d = i - pos;
        const ad = Math.abs(d);
        if (ad > 3) return null;
        const landed = i === last && ad < 0.5;
        return (
          <div
            key={i}
            style={{
              position: "absolute",
              left: 0,
              top: lh * 2 + d * lh,
              height: lh,
              display: "flex",
              alignItems: "center",
              fontSize,
              fontWeight: 650,
              letterSpacing: landed ? `${lerp(-0.02, 0.45, spread)}em` : "-0.02em",
              color: ad < 0.5 ? K.brand : K.inkSoft,
              opacity: (ad < 0.5 ? 1 : Math.max(0, 0.45 - (ad - 0.5) * 0.25)) * (landed ? 1 - spread : 1 - spread),
              filter: `blur(${blur + (landed ? spread * 6 : 0)}px)`,
              whiteSpace: "nowrap",
            }}
          >
            {it}
          </div>
        );
      })}
    </div>
  );
};

// ── Cursor: eased path, click press + ripple, arrow / cross / i-beam ─────
export type CursorKey = { f: number; x: number; y: number; click?: boolean; shape?: "arrow" | "cross" | "ibeam" };

export const Cursor: React.FC<{ keys: CursorKey[]; size?: number; hideBefore?: number; hideAfter?: number; sound?: boolean }> = (props) => (
  <>
    {props.sound !== false && props.keys.filter((k) => k.click).map((k, i) => <Sfx key={i} at={k.f} name="click" volume={0.55} />)}
    <CursorBody {...props} />
  </>
);

const CursorBody: React.FC<{ keys: CursorKey[]; size?: number; hideBefore?: number; hideAfter?: number }> = ({
  keys,
  size = 34,
  hideBefore = -Infinity,
  hideAfter = Infinity,
}) => {
  const f = useCurrentFrame();
  if (f < hideBefore || f > hideAfter || keys.length === 0) return null;
  const { x, y } = track(f, keys, { x: keys[0].x, y: keys[0].y });
  let shape: CursorKey["shape"] = "arrow";
  for (const k of keys) if (k.f <= f && k.shape) shape = k.shape;
  let press = 0;
  let ripple = -1;
  for (const k of keys) {
    if (!k.click) continue;
    const d = f - k.f;
    if (d >= -3 && d <= 4) press = 1 - Math.abs(d) / 4;
    if (d >= 0 && d <= 14) ripple = d / 14;
  }
  const fadeIn = prog(f, hideBefore, hideBefore + 6);
  return (
    <div style={{ position: "absolute", left: x, top: y, zIndex: 100, opacity: Number.isFinite(hideBefore) ? fadeIn : 1 }}>
      {ripple >= 0 && (
        <div
          style={{
            position: "absolute",
            left: -size * 0.9,
            top: -size * 0.9,
            width: size * 1.8,
            height: size * 1.8,
            borderRadius: "50%",
            border: `3px solid ${K.brand}`,
            opacity: 1 - ripple,
            transform: `scale(${lerp(0.3, 1.2, ripple)})`,
          }}
        />
      )}
      <div style={{ transform: `scale(${1 - press * 0.18})`, transformOrigin: "0 0" }}>
        {shape === "arrow" && (
          <svg width={size} height={size} viewBox="0 0 24 24" style={{ overflow: "visible", filter: "drop-shadow(0 2px 3px rgba(0,0,0,.35))" }}>
            <path d="M3 2 L3 19 L7.6 15 L10.6 21.6 L13.6 20.3 L10.7 13.8 L16.8 13.8 Z" fill="#111" stroke="#fff" strokeWidth={1.6} strokeLinejoin="round" />
          </svg>
        )}
        {shape === "cross" && (
          <svg width={size * 1.3} height={size * 1.3} viewBox="-12 -12 24 24" style={{ overflow: "visible", transform: "translate(-50%,-50%)" }}>
            <path d="M0 -11 V-3 M0 3 V11 M-11 0 H-3 M3 0 H11" stroke="#fff" strokeWidth={4} strokeLinecap="round" />
            <path d="M0 -11 V-3 M0 3 V11 M-11 0 H-3 M3 0 H11" stroke="#111" strokeWidth={1.8} strokeLinecap="round" />
          </svg>
        )}
        {shape === "ibeam" && (
          <svg width={size} height={size} viewBox="0 0 24 24" style={{ overflow: "visible", transform: "translate(-50%,-50%)" }}>
            <path d="M8 3 H16 M12 3 V21 M8 21 H16" stroke="#fff" strokeWidth={4} strokeLinecap="round" />
            <path d="M8 3 H16 M12 3 V21 M8 21 H16" stroke="#111" strokeWidth={1.8} strokeLinecap="round" />
          </svg>
        )}
      </div>
    </div>
  );
};

// ── Keycap (light) ─────────────────────────────────────────────────────────
export const Keycap: React.FC<{ label: string; at: number; pressAt?: number; size?: number }> = ({
  label,
  at,
  pressAt,
  size = 92,
}) => {
  const f = useCurrentFrame();
  const s = pop(f, at, 200, 13, 0.6);
  const pressed = pressAt !== undefined && f >= pressAt && f < pressAt + 10;
  return (
    <>
    {pressAt !== undefined && <Sfx at={pressAt} name="key" volume={0.45} />}
    <div
      style={{
        minWidth: size,
        height: size,
        padding: `0 ${size * 0.26}px`,
        borderRadius: size * 0.22,
        background: "linear-gradient(#FFFFFF,#F1F3F7)",
        border: `1px solid ${K.line}`,
        boxShadow: pressed ? "0 1px 0 #CBD2DE, 0 2px 6px rgba(20,40,90,.10)" : "0 5px 0 #CBD2DE, 0 14px 28px rgba(20,40,90,.16)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        fontSize: size * 0.42,
        fontWeight: 600,
        color: K.ink,
        opacity: Math.min(1, s * 1.5),
        transform: `translateY(${(1 - s) * 30 + (pressed ? 4 : 0)}px) scale(${lerp(0.7, 1, s)})`,
      }}
    >
      {label}
    </div>
    </>
  );
};

/** Fade a whole subtree in/out over [a,b] / [c,d]. */
export const Fade: React.FC<{ inAt?: number; inDur?: number; outAt?: number; outDur?: number; children: React.ReactNode }> = ({
  inAt = -100,
  inDur = 8,
  outAt = Infinity,
  outDur = 8,
  children,
}) => {
  const f = useCurrentFrame();
  const o = prog(f, inAt, inAt + inDur) * (1 - prog(f, outAt, outAt + outDur));
  return <AbsoluteFill style={{ opacity: o }}>{children}</AbsoluteFill>;
};
