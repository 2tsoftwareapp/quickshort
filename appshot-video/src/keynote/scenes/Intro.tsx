import React from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";
import { EASE, lerp, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { LogoLockup, Stage, WordRoller } from "../kit/motion";

// Logo reveal → lockup slides left → (once it has settled) roller spins through the product's
// features and lands on this episode's topic → topic tracks out.
export const Intro: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const slide = prog(f, B(1.6), B(2.7), EASE);
  const out = prog(f, B(5.7), B(6.9));
  const fontSize = 64;
  const lh = fontSize * 1.18;
  return (
    <Stage>
      <AbsoluteFill style={{ alignItems: "center", justifyContent: "center" }}>
        <div style={{ position: "relative", width: 0, height: 0 }}>
          <div
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              transform: `translate(-50%, -50%) translateX(${lerp(0, -290, slide)}px) scale(${lerp(1, 0.74, slide)})`,
              opacity: 1 - out,
              filter: `blur(${out * 10}px)`,
            }}
          >
            <LogoLockup size={92} from={2} wipe={B(1)} />
          </div>
          <div style={{ position: "absolute", left: 6, top: -lh * 2.5 }}>
            <WordRoller items={copy.roller} from={B(2.6)} dur={B(2.6)} fontSize={fontSize} spreadFrom={B(5.7)} />
          </div>
        </div>
      </AbsoluteFill>
    </Stage>
  );
};
