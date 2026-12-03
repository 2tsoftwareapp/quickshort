import React from "react";
import { useCurrentFrame } from "remotion";
import { pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { Laptop, SCREEN_X, SCREEN_Y, TRAY_X, TRAY_Y } from "../kit/devices";
import { Camera, CaptionPill, Cursor, Stage, useCam } from "../kit/motion";
import { Desktop } from "./common";

// Starts on the tray icon (where Wall left it), clicks it, and tilts the
// camera along the real Quickshort tray menu.
export const TRAY_BEATS = 7;

const ITEMS: (string | [string, string] | null)[] = [
  ["Capture Region", "⌘⇧S"],
  ["Recent Captures", "›"],
  null,
  "Open Screenshots Folder",
  "Settings…",
  ["✓ Launch at Login", ""],
  null,
  "Check for Updates…",
  "Quit Quickshort",
];

export const Tray: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const ix = SCREEN_X + TRAY_X;
  const iy = SCREEN_Y + TRAY_Y;

  const cam = useCam([
    { f: 0, x: ix, y: iy, s: 3.2 },
    { f: B(1.2) },
    { f: B(2.8), x: ix + 120, y: iy + 170, s: 1.75, rx: 20, ry: -18 },
    { f: B(5), x: ix + 110, y: iy + 165, s: 1.7, rx: 10, ry: -8 },
    { f: B(TRAY_BEATS), x: ix + 100, y: iy + 165, s: 1.66, rx: 6, ry: -5 },
  ]);

  const open = pop(f, B(1.1), 260, 20);
  const hover = prog(f, B(3), B(3.3));
  const glow = f >= B(1) ? 1 : 0;

  return (
    <Stage>
      <Camera cam={cam}>
        <Laptop>
          <Desktop trayGlow={glow} />
        </Laptop>
        {f >= B(1.1) && (
          <div
            style={{
              position: "absolute",
              left: ix - 12,
              top: iy + 18,
              width: 360,
              padding: 6,
              borderRadius: 14,
              background: "rgba(38,39,44,.94)",
              border: "1px solid rgba(255,255,255,.12)",
              boxShadow: "0 24px 60px rgba(10,15,30,.4)",
              color: "#F2F4F8",
              fontSize: 16,
              transformOrigin: "12px 0",
              transform: `scale(${0.9 + 0.1 * open})`,
              opacity: Math.min(1, open * 1.5),
            }}
          >
            {ITEMS.map((it, i) =>
              it === null ? (
                <div key={i} style={{ height: 1, margin: "5px 10px", background: "rgba(255,255,255,.12)" }} />
              ) : (
                <div
                  key={i}
                  style={{
                    height: 32,
                    borderRadius: 7,
                    padding: "0 12px",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    background: i === 0 ? `rgba(22,104,255,${hover})` : undefined,
                  }}
                >
                  <span>{typeof it === "string" ? it : it[0]}</span>
                  {typeof it !== "string" && <span style={{ opacity: 0.6 }}>{it[1]}</span>}
                </div>
              ),
            )}
          </div>
        )}
        <Cursor
          size={22}
          hideBefore={B(0.3)}
          keys={[
            { f: B(0.3), x: ix + 40, y: iy + 40 },
            { f: B(1), x: ix + 2, y: iy + 2, click: true },
            { f: B(3), x: ix + 120, y: iy + 34 },
            { f: B(TRAY_BEATS), x: ix + 130, y: iy + 36 },
          ]}
        />
      </Camera>
      <CaptionPill text={copy.tray[0]} accent={copy.tray[1]} from={B(2.4)} to={B(TRAY_BEATS) + 6} />
    </Stage>
  );
};
