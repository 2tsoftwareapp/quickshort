import React from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";
import { EASE, lerp, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { OverlayToolbar, TOOLBAR_W } from "../kit/capture";
import { Laptop, SCREEN_X, SCREEN_Y } from "../kit/devices";
import { Camera, CaptionPill, Cursor, Keycap, Stage, useCam } from "../kit/motion";
import { Desktop } from "./common";

// Close-up on the notch + tray icon → pull back to the laptop → ⌘⇧S →
// drag a region over the dashboard → overlay toolbar appears.
const SEL = { x0: 452, y0: 204, x1: 1468, y1: 845 }; // world coords

export const Hook: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();

  const cam = useCam([
    { f: 0, x: 960, y: SCREEN_Y + 14, s: 3.4 },
    { f: B(1.4) },
    { f: B(3.4), x: 960, y: 530, s: 1 },
    { f: B(5) },
    { f: B(7.4), y: 525, s: 1.05 },
    { f: B(10), y: 520, s: 1.08 },
  ]);

  const trayGlow = prog(f, B(0.4), B(0.9)) * (1 - prog(f, B(1.6), B(2.2)));
  const dim = prog(f, B(4.5), B(4.9));
  const drag = prog(f, B(5), B(7), EASE);
  const dragging = f >= B(5);
  const x1 = lerp(SEL.x0, SEL.x1, drag);
  const y1 = lerp(SEL.y0, SEL.y1, drag);
  const toolbar = prog(f, B(7.3), B(7.9));
  const keysOut = prog(f, B(4.8), B(5.2));

  // selection in screen-local coords
  const sx = SEL.x0 - SCREEN_X;
  const sy = SEL.y0 - SCREEN_Y;
  const sw = x1 - SEL.x0;
  const sh = y1 - SEL.y0;

  return (
    <Stage>
      <Camera cam={cam}>
        <Laptop>
          <Desktop trayGlow={trayGlow}>
            {dim > 0 && (
              <div style={{ position: "absolute", inset: 0, overflow: "hidden" }}>
                {dragging ? (
                  <div
                    style={{
                      position: "absolute",
                      left: sx,
                      top: sy,
                      width: sw,
                      height: sh,
                      boxShadow: `0 0 0 4000px rgba(8,12,24,${0.42 * dim})`,
                      outline: "2px solid #fff",
                    }}
                  />
                ) : (
                  <div style={{ position: "absolute", inset: 0, background: `rgba(8,12,24,${0.42 * dim})` }} />
                )}
              </div>
            )}
            {dragging && drag > 0.02 && (
              <div
                style={{
                  position: "absolute",
                  left: sx,
                  top: sy - 34,
                  padding: "4px 10px",
                  borderRadius: 8,
                  background: "rgba(28,29,33,.9)",
                  color: "#fff",
                  fontSize: 15,
                  fontWeight: 600,
                  opacity: 1 - toolbar,
                }}
              >
                {Math.round(sw * 2)} × {Math.round(sh * 2)}
              </div>
            )}
          </Desktop>
        </Laptop>
        {toolbar > 0 && (
          <div style={{ position: "absolute", left: 960 - TOOLBAR_W / 2, top: SEL.y1 - 92 }}>
            <OverlayToolbar active={-1} show={toolbar} />
          </div>
        )}
        <Cursor
          hideBefore={B(4.4)}
          keys={[
            { f: B(4.4), x: 760, y: 640, shape: "cross" },
            { f: B(5), x: SEL.x0, y: SEL.y0, click: true },
            { f: B(7), x: SEL.x1, y: SEL.y1 },
            { f: B(7.6), x: SEL.x1 - 40, y: SEL.y1 - 30, shape: "arrow" },
          ]}
        />
      </Camera>

      {/* hotkey, in screen space */}
      {f >= B(3.4) && keysOut < 1 && (
        <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", opacity: 1 - keysOut }}>
          <div style={{ display: "flex", gap: 22, transform: `translateY(${-keysOut * 20}px)` }}>
            <Keycap label="⌘" at={B(3.5)} pressAt={B(4.3)} />
            <Keycap label="⇧" at={B(3.75)} pressAt={B(4.3)} />
            <Keycap label="S" at={B(4)} pressAt={B(4.3)} />
          </div>
        </AbsoluteFill>
      )}

      <CaptionPill text={copy.hook[0]} accent={copy.hook[1]} from={B(7.4)} to={B(10) + 6} />
    </Stage>
  );
};
