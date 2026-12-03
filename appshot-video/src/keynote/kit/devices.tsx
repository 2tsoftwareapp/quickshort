import React from "react";
import { Img, staticFile } from "remotion";
import { K } from "../core";

// ── Laptop geometry (world units). Screen is SW×SH inside a 16px bezel. ──
export const LAP = { bezel: 16, SW: 1280, SH: 800, baseW: 1560, baseH: 28 } as const;
/** Default world placement: screen at (320,110) → laptop centred in 1920×1080. */
export const LAP_X = 304;
export const LAP_Y = 94;
export const SCREEN_X = LAP_X + LAP.bezel;
export const SCREEN_Y = LAP_Y + LAP.bezel;

export const Laptop: React.FC<{ x?: number; y?: number; children?: React.ReactNode }> = ({
  x = LAP_X,
  y = LAP_Y,
  children,
}) => {
  const ow = LAP.SW + LAP.bezel * 2;
  const oh = LAP.SH + LAP.bezel * 2;
  return (
    <div style={{ position: "absolute", left: x, top: y, width: ow, height: oh + LAP.baseH }}>
      {/* lid */}
      <div
        style={{
          position: "absolute",
          inset: `0 0 ${LAP.baseH}px 0`,
          borderRadius: 34,
          background: "#0B0C0F",
          boxShadow: "inset 0 0 0 2px #2A2C31, 0 40px 90px rgba(20,40,90,.22)",
        }}
      >
        <div
          style={{
            position: "absolute",
            left: LAP.bezel,
            top: LAP.bezel,
            width: LAP.SW,
            height: LAP.SH,
            borderRadius: 12,
            overflow: "hidden",
            background: "#DDE7F7",
          }}
        >
          {children}
        </div>
        {/* notch */}
        <div
          style={{
            position: "absolute",
            left: ow / 2 - 95,
            top: LAP.bezel - 1,
            width: 190,
            height: 28,
            borderRadius: "0 0 14px 14px",
            background: "#0B0C0F",
          }}
        >
          <div style={{ position: "absolute", left: 89, top: 9, width: 10, height: 10, borderRadius: 5, background: "#1C2230" }} />
        </div>
      </div>
      {/* base */}
      <div
        style={{
          position: "absolute",
          left: (ow - LAP.baseW) / 2,
          top: oh - 2,
          width: LAP.baseW,
          height: LAP.baseH,
          borderRadius: "4px 4px 26px 26px",
          background: "linear-gradient(#E9ECF1 0%, #C9CED7 55%, #A9AFB9 100%)",
          boxShadow: "0 24px 40px rgba(20,40,90,.18)",
        }}
      >
        <div style={{ position: "absolute", left: LAP.baseW / 2 - 120, top: 0, width: 240, height: 10, borderRadius: "0 0 10px 10px", background: "#B9BFC9" }} />
      </div>
    </div>
  );
};

// ── Wallpaper: an original soft "bloom" in brand blues ───────────────────
export const Wallpaper: React.FC<{ w?: number; h?: number; blur?: number }> = ({ w = 1280, h = 800, blur = 0 }) => (
  <svg width={w} height={h} viewBox="0 0 1280 800" preserveAspectRatio="xMidYMid slice" style={{ position: "absolute", inset: 0, filter: blur ? `blur(${blur}px)` : undefined }}>
    <defs>
      <linearGradient id="wp-bg" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stopColor="#EEF4FF" />
        <stop offset="1" stopColor="#D5E3FA" />
      </linearGradient>
      <linearGradient id="wp-petal" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stopColor="#0E4FFF" />
        <stop offset="1" stopColor="#14D0F5" />
      </linearGradient>
      <filter id="wp-soft">
        <feGaussianBlur stdDeviation="3" />
      </filter>
    </defs>
    <rect width="1280" height="800" fill="url(#wp-bg)" />
    <g transform="translate(760 620)" filter="url(#wp-soft)">
      {[-70, -40, -10, 20, 50, 80, 110, 140].map((a, i) => (
        <ellipse key={i} rx={420 - i * 18} ry={120 - i * 4} transform={`rotate(${a}) translate(170 0)`} fill="url(#wp-petal)" opacity={0.34 + i * 0.05} />
      ))}
      <circle r="90" fill="#0A3FE0" opacity="0.55" />
    </g>
  </svg>
);

// ── Menu bar with the Quickshort tray icon ───────────────────────────────
export const TRAY_X = 900; // screen-local centre of the tray icon
export const TRAY_Y = 15;

export const MenuBar: React.FC<{ trayGlow?: number }> = ({ trayGlow = 0 }) => (
  <div
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      right: 0,
      height: 30,
      background: "rgba(255,255,255,0.62)",
      display: "flex",
      alignItems: "center",
      fontSize: 13,
      fontWeight: 600,
      color: "#1B2233",
    }}
  >
    <div style={{ display: "flex", gap: 18, paddingLeft: 18 }}>
      <span style={{ fontWeight: 800 }}>●</span>
      <span>File</span>
      <span style={{ fontWeight: 500 }}>Edit</span>
      <span style={{ fontWeight: 500 }}>View</span>
    </div>
    <div style={{ position: "absolute", left: TRAY_X - 11, top: 4, width: 22, height: 22, borderRadius: 6, background: trayGlow ? `rgba(22,104,255,${0.18 * trayGlow})` : undefined }}>
      <Img src={staticFile("icon.png")} style={{ width: 18, height: 18, margin: 2, borderRadius: 4 }} />
    </div>
    <div style={{ position: "absolute", right: 18, display: "flex", gap: 16, alignItems: "center", fontWeight: 500 }}>
      <svg width="16" height="12" viewBox="0 0 16 12"><path d="M1 4 Q8 -2 15 4 M3.5 6.5 Q8 2.5 12.5 6.5 M6 9 Q8 7.4 10 9" stroke="#1B2233" strokeWidth="1.6" fill="none" strokeLinecap="round" /></svg>
      <svg width="24" height="12" viewBox="0 0 24 12"><rect x=".5" y=".5" width="20" height="11" rx="3" stroke="#1B2233" fill="none" /><rect x="2.5" y="2.5" width="14" height="7" rx="1.5" fill="#1B2233" /><rect x="21.5" y="4" width="2" height="4" rx="1" fill="#1B2233" /></svg>
      <span>15:42</span>
    </div>
  </div>
);

// ── Browser-ish window holding the mock page ─────────────────────────────
export const MockWindow: React.FC<{ width: number; url?: string; children: React.ReactNode }> = ({ width, url = "analytics.shopnow.io", children }) => (
  <div style={{ width, borderRadius: 14, overflow: "hidden", background: "#fff", boxShadow: K.shadow, border: "1px solid rgba(15,23,41,.08)" }}>
    <div style={{ height: 40, display: "flex", alignItems: "center", padding: "0 16px", gap: 8, background: "#F6F7FA", borderBottom: `1px solid ${K.line}` }}>
      {["#FF5F57", "#FEBC2E", "#28C840"].map((c) => (
        <div key={c} style={{ width: 12, height: 12, borderRadius: 6, background: c }} />
      ))}
      <div style={{ margin: "0 auto", width: 360, height: 24, borderRadius: 7, background: "#ECEEF3", fontSize: 12, color: K.inkSoft, display: "flex", alignItems: "center", justifyContent: "center" }}>{url}</div>
    </div>
    {children}
  </div>
);

/** Scale a fixed-size child to a target width. */
export const Scaled: React.FC<{ w: number; h: number; to: number; children: React.ReactNode }> = ({ w, h, to, children }) => {
  const s = to / w;
  return (
    <div style={{ width: to, height: h * s, position: "relative", overflow: "hidden" }}>
      <div style={{ width: w, height: h, transform: `scale(${s})`, transformOrigin: "0 0", position: "absolute" }}>{children}</div>
    </div>
  );
};
