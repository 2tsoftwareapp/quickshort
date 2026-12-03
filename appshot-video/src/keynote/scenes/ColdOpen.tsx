import React from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";
import { EASE, K, lerp, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { GradText, Sfx, Stage } from "../kit/motion";

// Night cold open: three verbs slam in on the beat, each acted out by the
// tool it names (marquee, red markup, share link), then sum up and open a
// circle of light into the intro.
export const COLD_OPEN_BEATS = 8;

const WORD = 196;

/** The word itself: slams in at `at` (scale + blur), holds until `until`. */
const Slam: React.FC<{ at: number; until: number; children: React.ReactNode }> = ({ at, until, children }) => {
  const f = useCurrentFrame();
  if (f < at || f >= until) return null;
  const s = pop(f, at, 320, 19, 0.6);
  return (
    <AbsoluteFill style={{ alignItems: "center", justifyContent: "center" }}>
      <div
        style={{
          position: "relative",
          fontSize: WORD,
          fontWeight: 800,
          letterSpacing: "-0.045em",
          lineHeight: 1,
          opacity: Math.min(1, s * 2),
          transform: `scale(${lerp(1.35, 1, s)})`,
          filter: `blur(${Math.max(0, 1 - s) * 22}px)`,
          padding: "10px 26px 26px",
        }}
      >
        {children}
      </div>
    </AbsoluteFill>
  );
};

/** Selection marquee that drags open around its parent, with a size tag. */
const Marquee: React.FC<{ p: number }> = ({ p }) => {
  const handle = (l: string, t: string) => (
    <div style={{ position: "absolute", left: l, top: t, width: 24, height: 24, margin: -12, borderRadius: 6, background: "#fff", border: `4px solid ${K.brand}`, opacity: p >= 1 ? 1 : 0 }} />
  );
  return (
    <div style={{ position: "absolute", inset: -30, clipPath: `inset(-20px ${(1 - p) * 100}% ${(1 - p) * 100}% -20px)` }}>
      <div style={{ position: "absolute", inset: 0, border: `5px dashed #FFFFFF`, borderRadius: 8, background: "rgba(22,104,255,.18)", boxShadow: "0 0 0 1px rgba(77,141,255,.5), 0 0 60px rgba(22,104,255,.45), inset 0 0 40px rgba(22,104,255,.25)" }} />
      {handle("0%", "0%")}
      {handle("100%", "0%")}
      {handle("0%", "100%")}
      {handle("100%", "100%")}
      <div style={{ position: "absolute", left: 0, top: -54, padding: "6px 12px", borderRadius: 8, background: K.brand, fontSize: 24, fontWeight: 600, letterSpacing: 0, color: "#fff", opacity: p }}>
        {Math.round(1180 * p)} × {Math.round(300 * p)}
      </div>
    </div>
  );
};

/** Hand-drawn red ellipse + step badge + arrow around its parent. */
const RedMarkup: React.FC<{ draw: number; badge: number; arrow: number }> = ({ draw, badge, arrow }) => (
  <>
    <svg style={{ position: "absolute", left: -60, top: -50, width: "calc(100% + 120px)", height: "calc(100% + 100px)", overflow: "visible" }} viewBox="0 0 100 100" preserveAspectRatio="none">
      <path
        d="M 52 4 C 82 3, 99 22, 98 50 C 97 80, 74 97, 46 96 C 18 95, 2 76, 3 48 C 4 22, 24 6, 58 7"
        fill="none"
        stroke={K.mark}
        strokeWidth={6}
        vectorEffect="non-scaling-stroke"
        strokeLinecap="round"
        pathLength={1}
        strokeDasharray={1}
        strokeDashoffset={1 - draw}
      />
    </svg>
    <div
      style={{
        position: "absolute",
        right: -64,
        top: -56,
        width: 64,
        height: 64,
        borderRadius: 32,
        background: K.mark,
        color: "#fff",
        fontSize: 36,
        fontWeight: 800,
        letterSpacing: 0,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        transform: `scale(${badge})`,
        boxShadow: "0 8px 24px rgba(255,59,48,.45)",
      }}
    >
      1
    </div>
    <svg style={{ position: "absolute", left: -250, bottom: -150, width: 260, height: 200, overflow: "visible" }} viewBox="0 0 260 200">
      <path d="M 10 190 L 215 40" stroke={K.mark} strokeWidth={9} strokeLinecap="round" pathLength={1} strokeDasharray={1} strokeDashoffset={1 - arrow} />
      <path d="M 170 40 L 222 34 L 206 84" fill="none" stroke={K.mark} strokeWidth={9} strokeLinecap="round" strokeLinejoin="round" opacity={arrow >= 0.95 ? 1 : 0} />
    </svg>
  </>
);

const LinkIcon: React.FC<{ size: number; color: string }> = ({ size, color }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} strokeWidth={2.4} strokeLinecap="round" strokeLinejoin="round">
    <path d="M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7" />
    <path d="M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7" />
  </svg>
);

export const ColdOpen: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const [w1, w2, w3] = copy.verbs;
  const at = [B(0.5), B(2), B(3.5), B(5)];
  const reveal = prog(f, B(6.5), B(7.9), EASE);
  const sum = pop(f, at[3], 200, 18);
  const sumOut = prog(f, B(6.4), B(7.2));

  return (
    <Stage dark>
      {/* dot grid, masked to the centre */}
      <AbsoluteFill
        style={{
          backgroundImage: "radial-gradient(rgba(255,255,255,.16) 1.4px, transparent 1.6px)",
          backgroundSize: "38px 38px",
          backgroundPosition: `${f * 0.4}px ${f * 0.25}px`,
          maskImage: "radial-gradient(900px 560px at 50% 50%, black, transparent)",
          WebkitMaskImage: "radial-gradient(900px 560px at 50% 50%, black, transparent)",
          opacity: 0.6,
        }}
      />

      <Slam at={at[0]} until={at[1]}>
        <span style={{ color: K.nightInk }}>{w1}</span>
        <Marquee p={prog(f, at[0] + B(0.25), at[0] + B(1), EASE)} />
      </Slam>

      <Slam at={at[1]} until={at[2]}>
        <span style={{ color: K.nightInk }}>{w2}</span>
        <RedMarkup draw={prog(f, at[1] + B(0.2), at[1] + B(0.9), EASE)} badge={pop(f, at[1] + B(0.75), 260, 13)} arrow={prog(f, at[1] + B(0.5), at[1] + B(1.05), EASE)} />
      </Slam>

      <Slam at={at[2]} until={at[3]}>
        <GradText grad="linear-gradient(100deg,#4D8DFF 0%,#00D2F5 60%,#7CF0FF 100%)">{w3}</GradText>
        <div style={{ position: "absolute", left: "50%", top: "100%", marginTop: 12, transform: `translateX(-50%) translateY(${(1 - pop(f, at[2] + B(0.45), 220, 16)) * 30}px)`, opacity: prog(f, at[2] + B(0.45), at[2] + B(0.75)) }}>
          <div style={{ display: "flex", alignItems: "center", gap: 14, padding: "14px 22px 14px 18px", borderRadius: 18, background: "rgba(255,255,255,.08)", border: `1px solid ${K.nightLine}`, fontSize: 28, fontWeight: 600, letterSpacing: 0, whiteSpace: "nowrap", color: K.nightInk }}>
            <LinkIcon size={28} color="#5FB4FF" />
            {copy.shareLink}
            <span style={{ marginLeft: 8, padding: "6px 14px", borderRadius: 10, background: K.good, fontSize: 22, fontWeight: 700, opacity: prog(f, at[2] + B(1), at[2] + B(1.2)) }}>Copied</span>
          </div>
        </div>
      </Slam>

      {/* sum-up: the three verbs in a row, then the promise */}
      {f >= at[3] && (
        <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", opacity: 1 - sumOut, transform: `scale(${lerp(1, 1.06, sumOut)})` }}>
          <div style={{ display: "flex", gap: 34, fontSize: 64, fontWeight: 700, letterSpacing: "-0.03em", color: K.nightSoft, transform: `translateY(${(1 - sum) * 24}px)`, opacity: Math.min(1, sum * 1.5) }}>
            <span>{w1}</span>
            <span>{w2}</span>
            <GradText>{w3}</GradText>
          </div>
          <div style={{ marginTop: 26, fontSize: 118, fontWeight: 800, letterSpacing: "-0.045em", lineHeight: 1, opacity: prog(f, at[3] + B(0.6), at[3] + B(1)), transform: `translateY(${(1 - pop(f, at[3] + B(0.6), 220, 17)) * 40}px)` }}>
            {copy.promise}
          </div>
        </AbsoluteFill>
      )}

      {/* circle of light opens into the (light) intro */}
      {reveal > 0 && (
        <AbsoluteFill
          style={{
            background: `radial-gradient(1200px 700px at 50% 40%, #FFFFFF 0%, ${K.bg} 70%)`,
            clipPath: `circle(${reveal * 1150}px at 50% 50%)`,
          }}
        />
      )}

      {at.slice(0, 3).map((a, i) => (
        <Sfx key={i} at={a} name="impact" volume={0.55} />
      ))}
      <Sfx at={at[3]} name="pop" volume={0.35} />
      <Sfx at={B(6.5) - 14} name="riser" volume={0.35} />
    </Stage>
  );
};
