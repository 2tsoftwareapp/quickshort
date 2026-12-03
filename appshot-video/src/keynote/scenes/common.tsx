import React from "react";
import { K } from "../core";
import { AnnotatedPage, MarkupState, MARKUP_NONE, PAGE } from "../kit/capture";
import { MenuBar, MockWindow, Scaled, Wallpaper } from "../kit/devices";

/** Window placement on the laptop screen (screen-local). */
export const WIN = { x: 140, y: 62, w: 1000, title: 40 } as const;
export const WIN_PAGE_SCALE = WIN.w / PAGE.w;

/** Laptop screen content: wallpaper, menu bar and (optionally) the dashboard window. */
export const Desktop: React.FC<{ trayGlow?: number; window?: boolean; markup?: MarkupState; children?: React.ReactNode }> = ({
  trayGlow = 0,
  window = true,
  markup = MARKUP_NONE,
  children,
}) => (
  <>
    <Wallpaper />
    {window && (
      <div style={{ position: "absolute", left: WIN.x, top: WIN.y }}>
        <MockWindow width={WIN.w}>
          <Scaled w={PAGE.w} h={PAGE.h} to={WIN.w}>
            <AnnotatedPage s={markup} />
          </Scaled>
        </MockWindow>
      </div>
    )}
    <MenuBar trayGlow={trayGlow} />
    {children}
  </>
);

/** A captured image as a floating card. */
export const CaptureCard: React.FC<{ s: MarkupState; width: number; ocr?: number; radius?: number }> = ({ s, width, ocr = 0, radius = 18 }) => (
  <div style={{ width, borderRadius: radius, overflow: "hidden", boxShadow: K.shadow, background: "#fff" }}>
    <Scaled w={PAGE.w} h={PAGE.h} to={width}>
      <AnnotatedPage s={s} ocr={ocr} />
    </Scaled>
  </div>
);

/** Blurred page silhouettes that give the stage depth. */
export const DecorPages: React.FC<{ items: { x: number; y: number; w: number; r?: number }[]; blur?: number; opacity?: number }> = ({
  items,
  blur = 6,
  opacity = 0.55,
}) => (
  <>
    {items.map((it, i) => (
      <div
        key={i}
        style={{
          position: "absolute",
          left: it.x,
          top: it.y,
          width: it.w,
          height: it.w * 0.62,
          borderRadius: 16,
          background: "#fff",
          boxShadow: K.shadowSm,
          filter: `blur(${blur}px)`,
          opacity,
          transform: `rotate(${it.r ?? 0}deg)`,
          padding: it.w * 0.07,
          boxSizing: "border-box",
        }}
      >
        <div style={{ width: "45%", height: it.w * 0.04, borderRadius: 4, background: "#C9D3E6" }} />
        <div style={{ display: "flex", gap: it.w * 0.03, alignItems: "flex-end", height: "45%", marginTop: it.w * 0.05 }}>
          {[40, 65, 50, 80, 60, 90].map((h, j) => (
            <div key={j} style={{ flex: 1, height: `${h}%`, borderRadius: 4, background: j % 3 === 1 ? "#8FB4FF" : "#DCE6F8" }} />
          ))}
        </div>
        {[90, 70, 80].map((w, j) => (
          <div key={j} style={{ width: `${w}%`, height: it.w * 0.025, borderRadius: 3, background: "#E3E8F2", marginTop: it.w * 0.03 }} />
        ))}
      </div>
    ))}
  </>
);
