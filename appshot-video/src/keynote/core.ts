import { createContext, useContext } from "react";
import { Easing, spring } from "remotion";
import { loadFont } from "@remotion/google-fonts/Inter";

// ── Canvas ────────────────────────────────────────────────────────────────
export const W = 1920;
export const H = 1080;
export const FPS = 30;

// ── Look (light, Apple-keynote style; brand from the Quickshort icon) ─────
export const { fontFamily } = loadFont("normal", {
  weights: ["400", "500", "600", "700", "800"],
  subsets: ["latin"],
});

export const K = {
  bg: "#F2F4F8",
  ink: "#0F1729",
  inkSoft: "#5B6478",
  inkFaint: "#98A1B3",
  line: "#E3E7EE",
  card: "#FFFFFF",
  brand: "#1668FF",
  brand2: "#00C8F0",
  brandGrad: "linear-gradient(135deg,#1460FF 0%,#00D2F5 100%)",
  hud: "#1C1D21",
  mark: "#FF3B30",
  night: "#05070C",
  nightCard: "#0E121B",
  nightLine: "rgba(255,255,255,0.08)",
  nightInk: "#F4F6FB",
  nightSoft: "#8B93A7",
  good: "#16A34A",
  shadow: "0 30px 80px rgba(20,40,90,0.18), 0 6px 18px rgba(20,40,90,0.10)",
  shadowSm: "0 10px 30px rgba(20,40,90,0.14), 0 2px 6px rgba(20,40,90,0.08)",
} as const;

// ── Beat grid: every scene is measured in beats of the music track ───────
export const BpmContext = createContext(120);
export const beatsToFrames = (bpm: number, n: number) => Math.round((n * 60 * FPS) / bpm);
/** `const B = useBeat(); B(2)` → frames in two beats. */
export const useBeat = () => {
  const bpm = useContext(BpmContext);
  return (n: number) => beatsToFrames(bpm, n);
};

// ── Easing / tweening ──────────────────────────────────────────────────────
export type EaseFn = (t: number) => number;
export const EASE: EaseFn = Easing.bezier(0.65, 0, 0.35, 1); // camera in-out
export const OUT: EaseFn = Easing.bezier(0.16, 1, 0.3, 1); // UI ease-out
export const ROLL: EaseFn = Easing.bezier(0.55, 0, 0.12, 1); // slot-roller

const clamp01 = (t: number) => Math.min(1, Math.max(0, t));

/** Eased 0→1 progress between frames a and b. */
export const prog = (f: number, a: number, b: number, ease: EaseFn = OUT) =>
  b <= a ? (f >= b ? 1 : 0) : ease(clamp01((f - a) / (b - a)));

export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;

/** Spring that starts at frame `at` (0 before). */
export const pop = (f: number, at: number, stiff = 170, damping = 14, mass = 0.7) =>
  spring({ frame: f - at, fps: FPS, config: { stiffness: stiff, damping, mass } });

/** Keyframe track over a record of numbers; missing props carry forward. */
export type Key<T> = { f: number; ease?: EaseFn } & Partial<T>;

export function track<T extends Record<string, number>>(frame: number, keys: Key<T>[], base: T): T {
  if (keys.length === 0) return base;
  const props = Object.keys(base) as (keyof T)[];
  const full: { f: number; ease?: EaseFn; v: T }[] = [];
  let prev = base;
  for (const k of keys) {
    const v = { ...prev } as T;
    for (const p of props) if (k[p] !== undefined) v[p] = k[p] as T[keyof T];
    full.push({ f: k.f, ease: k.ease, v });
    prev = v;
  }
  if (frame <= full[0].f) return full[0].v;
  for (let i = 0; i < full.length - 1; i++) {
    const a = full[i];
    const b = full[i + 1];
    if (frame < b.f) {
      const t = prog(frame, a.f, b.f, b.ease ?? EASE);
      const out = {} as T;
      for (const p of props) out[p] = lerp(a.v[p], b.v[p], t) as T[keyof T];
      return out;
    }
  }
  return full[full.length - 1].v;
}
