import React from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";
import { EASE, K, lerp, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { GradText, Sfx, Stage } from "../kit/motion";

// Night bento: four product facts land one per beat, then the grid pushes
// through the camera into the end card.
export const FACTS_BEATS = 7;

const TW = 780;
const TH = 330;
const GAP = 28;
const GRADS = [
  "linear-gradient(100deg,#FF8A3D 0%,#FF4D6D 100%)",
  "linear-gradient(100deg,#4D8DFF 0%,#00D2F5 100%)",
  "linear-gradient(100deg,#7C5CFF 0%,#C66BFF 100%)",
  "linear-gradient(100deg,#22C58B 0%,#B7F36B 100%)",
];

export const Facts: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const out = prog(f, B(6.1), B(7), EASE);
  const push = prog(f, 0, B(6.1), (x) => x);
  const gw = TW * 2 + GAP;
  const gh = TH * 2 + GAP;

  return (
    <Stage dark>
      <AbsoluteFill style={{ perspective: 2000 }}>
        <div
          style={{
            position: "absolute",
            left: 960 - gw / 2,
            top: 540 - gh / 2,
            width: gw,
            height: gh,
            transform: `rotateX(${lerp(8, 2, push)}deg) rotateY(${lerp(-7, 3, push)}deg) scale(${lerp(0.94, 1.0, push) * lerp(1, 1.7, out)})`,
            opacity: 1 - out,
            filter: `blur(${out * 14}px)`,
          }}
        >
          {copy.facts.map((t, i) => {
            const at = B(0.4 + i * 0.9);
            const p = pop(f, at, 210, 17);
            const sweep = prog(f, at + B(0.3), at + B(1.3), EASE);
            return (
              <div
                key={i}
                style={{
                  position: "absolute",
                  left: (i % 2) * (TW + GAP),
                  top: Math.floor(i / 2) * (TH + GAP),
                  width: TW,
                  height: TH,
                  borderRadius: 34,
                  background: `linear-gradient(160deg, #121726 0%, ${K.nightCard} 100%)`,
                  border: `1px solid ${K.nightLine}`,
                  boxShadow: "0 40px 80px rgba(0,0,0,.45)",
                  overflow: "hidden",
                  padding: "46px 52px",
                  boxSizing: "border-box",
                  opacity: Math.min(1, p * 1.5),
                  transform: `translateY(${(1 - p) * 60}px) scale(${lerp(0.92, 1, p)})`,
                }}
              >
                {/* light sweep */}
                <div style={{ position: "absolute", top: 0, bottom: 0, width: 260, left: lerp(-300, TW + 40, sweep), background: "linear-gradient(100deg, transparent, rgba(255,255,255,.07), transparent)", transform: "skewX(-18deg)" }} />
                {/* colour glow in the corner */}
                <div style={{ position: "absolute", right: -160, bottom: -200, width: 460, height: 460, borderRadius: "50%", background: GRADS[i], opacity: 0.16, filter: "blur(60px)" }} />
                <div style={{ fontSize: 150, fontWeight: 800, letterSpacing: "-0.05em", lineHeight: 1 }}>
                  <GradText grad={GRADS[i]}>{t.big}</GradText>
                </div>
                <div style={{ marginTop: 26, fontSize: 34, fontWeight: 600, color: K.nightSoft, letterSpacing: "-0.01em", lineHeight: 1.25 }}>{t.label}</div>
              </div>
            );
          })}
        </div>
      </AbsoluteFill>
      {copy.facts.map((_, i) => (
        <Sfx key={i} at={B(0.4 + i * 0.9)} name="pop" volume={0.3} />
      ))}
    </Stage>
  );
};
