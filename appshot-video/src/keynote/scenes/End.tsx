import React from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame } from "remotion";
import { EASE, K, lerp, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { MARKUP_DONE } from "../kit/capture";
import { GradText, Sfx, Stage } from "../kit/motion";
import { CaptureCard } from "./common";

// Hero end card: glowing icon with pulse rings, wordmark, tagline, platform
// chips and the repo URL, framed by two floating captures.
export const END_BEATS = 9;

const GitHubMark: React.FC<{ size: number }> = ({ size }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor">
    <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
  </svg>
);

const Floating: React.FC<{ side: -1 | 1; f: number; enter: number }> = ({ side, f, enter }) => (
  <div
    style={{
      position: "absolute",
      left: 960 + side * 740 - 260,
      top: 390 + Math.sin(f * 0.035 + (side > 0 ? 1.5 : 0)) * 12,
      transform: `perspective(1600px) rotateY(${-side * 26}deg) rotateZ(${side * 3}deg) translateX(${side * (1 - enter) * 260}px)`,
      opacity: enter * 0.95,
      filter: "blur(1.5px)",
    }}
  >
    <CaptureCard s={MARKUP_DONE} width={520} />
  </div>
);

export const End: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const icon = pop(f, B(0.3), 150, 12);
  const word = prog(f, B(0.9), B(1.7));
  const tag = pop(f, B(1.7), 170, 17);
  const chips = (i: number) => pop(f, B(2.5) + i * 3, 220, 16);
  const url = pop(f, B(3.3), 190, 17);
  const shine = prog(f, B(4.4), B(5.4), EASE);
  const out = prog(f, B(END_BEATS) - 18, B(END_BEATS));
  const rings = [B(0.3), B(1.3)];
  const chipList = [...copy.platforms, copy.license];

  return (
    <Stage ambient={1.7}>
      <AbsoluteFill style={{ opacity: 1 - out }}>
        <Floating side={-1} f={f} enter={prog(f, B(0.6), B(2), EASE)} />
        <Floating side={1} f={f} enter={prog(f, B(0.8), B(2.2), EASE)} />

        <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", paddingBottom: 20 }}>
          {/* icon + pulse rings */}
          <div style={{ position: "relative", width: 168, height: 168 }}>
            {rings.map((r, i) => {
              const t = prog(f, r, r + B(2.2), (x) => 1 - Math.pow(1 - x, 2));
              if (f < r || t >= 1) return null;
              return (
                <div key={i} style={{ position: "absolute", left: 84 - 120, top: 84 - 120, width: 240, height: 240, borderRadius: "50%", border: `2px solid ${K.brand}`, opacity: (1 - t) * 0.5, transform: `scale(${lerp(0.7, 2.6, t)})` }} />
              );
            })}
            <div style={{ position: "absolute", inset: 0, borderRadius: 40, overflow: "hidden", transform: `scale(${lerp(0.4, 1, icon)})`, opacity: Math.min(1, icon * 1.4), boxShadow: `0 30px 70px rgba(22,104,255,${0.35 * Math.min(1, icon)})` }}>
              <Img src={staticFile("icon.png")} style={{ width: "100%", height: "100%" }} />
              <div style={{ position: "absolute", top: -40, bottom: -40, width: 70, left: lerp(-120, 260, shine), background: "linear-gradient(90deg, transparent, rgba(255,255,255,.75), transparent)", transform: "rotate(18deg)" }} />
            </div>
          </div>

          <div style={{ marginTop: 34, fontSize: 124, fontWeight: 800, letterSpacing: "-0.05em", lineHeight: 1, clipPath: `inset(-20% ${(1 - word) * 100}% -20% 0)`, transform: `translateX(${(1 - word) * -30}px)` }}>
            Quickshort
          </div>

          <div style={{ marginTop: 30, fontSize: 50, fontWeight: 700, letterSpacing: "-0.03em", opacity: Math.min(1, tag * 1.4), transform: `translateY(${(1 - tag) * 24}px)` }}>
            {copy.tagline[0]} <GradText>{copy.tagline[1]}</GradText>
          </div>

          <div style={{ marginTop: 40, display: "flex", gap: 14 }}>
            {chipList.map((c, i) => {
              const p = chips(i);
              const last = i === chipList.length - 1;
              return (
                <div
                  key={c}
                  style={{
                    padding: "12px 24px",
                    borderRadius: 999,
                    fontSize: 26,
                    fontWeight: 650,
                    background: last ? K.brandGrad : "rgba(255,255,255,.9)",
                    color: last ? "#fff" : K.ink,
                    border: last ? "none" : `1px solid ${K.line}`,
                    boxShadow: K.shadowSm,
                    opacity: Math.min(1, p * 1.5),
                    transform: `translateY(${(1 - p) * 20}px) scale(${lerp(0.9, 1, p)})`,
                  }}
                >
                  {c}
                </div>
              );
            })}
          </div>

          <div
            style={{
              marginTop: 34,
              display: "flex",
              alignItems: "center",
              gap: 14,
              padding: "14px 28px",
              borderRadius: 18,
              background: K.hud,
              color: "#fff",
              fontSize: 28,
              fontWeight: 600,
              opacity: Math.min(1, url * 1.4),
              transform: `translateY(${(1 - url) * 20}px)`,
            }}
          >
            <GitHubMark size={30} />
            {copy.url}
          </div>
        </AbsoluteFill>
      </AbsoluteFill>
      <Sfx at={B(0.3)} name="impact" volume={0.4} />
      {chipList.map((_, i) => (
        <Sfx key={i} at={B(2.5) + i * 3} name="click" volume={0.3} />
      ))}
    </Stage>
  );
};
