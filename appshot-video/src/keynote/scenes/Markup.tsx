import React from "react";
import { useCurrentFrame } from "remotion";
import { EASE, Key, pop, prog, useBeat } from "../core";
import { useEpisode } from "../episode";
import { MarkupState, OverlayToolbar, PAGE, TOOLBAR_W } from "../kit/capture";
import { Cam, Camera, CaptionPill, Cursor, CursorKey, Stage, useCam } from "../kit/motion";
import { CaptureCard, DecorPages } from "./common";

// Five markup tools, four beats each. The camera pushes in on every target,
// annotations accumulate, then a tilted recap shows the finished capture.
const PER = 4; // beats per feature
const O = { x: 360, y: 125 }; // card origin in world
const w = (x: number, y: number) => ({ x: O.x + x, y: O.y + y });

const FOCUS: { x: number; y: number; s: number; ry: number }[] = [
  { ...w(216, 234), s: 1.5, ry: 5 }, // rect
  { ...w(640, 430), s: 1.45, ry: -5 }, // arrow
  { ...w(960, 530), s: 1.4, ry: 5 }, // steps
  { ...w(330, 420), s: 1.45, ry: -4 }, // text
  { ...w(976, 501), s: 1.7, ry: 4 }, // blur
];

export const MARKUP_BEATS = PER * FOCUS.length + 2.5;

export const Markup: React.FC = () => {
  const f = useCurrentFrame();
  const B = useBeat();
  const { copy } = useEpisode();
  const t = (i: number) => B(PER * i);
  const end = B(MARKUP_BEATS);
  const recap = t(FOCUS.length);

  const camKeys: Key<Cam>[] = [{ f: 0, x: 960, y: 520, s: 0.9 }];
  FOCUS.forEach((c, i) => {
    camKeys.push({ f: t(i) + B(0.2) }, { f: t(i) + B(1.2), x: c.x, y: c.y, s: c.s, ry: c.ry, rx: 0 });
  });
  camKeys.push({ f: recap + B(0.1) }, { f: recap + B(1.4), x: 960, y: 520, s: 0.86, rx: 10, ry: -12 }, { f: end, x: 960, y: 515, s: 0.84, rx: 8, ry: -9 });
  const cam = useCam(camKeys);

  const { rect, arrow, steps, text, blur } = PAGE;
  const s: MarkupState = {
    rect: prog(f, t(0) + B(1.2), t(0) + B(2.6), EASE),
    arrow: prog(f, t(1) + B(1.2), t(1) + B(2.4), EASE),
    steps: [pop(f, t(2) + B(1.2), 220, 12), pop(f, t(2) + B(1.9), 220, 12), pop(f, t(2) + B(2.6), 220, 12)],
    text: prog(f, t(3) + B(1.4), t(3) + B(3.2), (x) => x),
    blur: prog(f, t(4) + B(1.2), t(4) + B(2.6), EASE),
    caret: f >= t(3) + B(1.2) && f < t(4) && Math.floor(f / 8) % 2 === 0,
  };

  // toolbar highlight slides to the active tool at the start of each feature
  let active = 0;
  for (let i = 1; i < FOCUS.length; i++) active += prog(f, t(i) + B(0.3), t(i) + B(0.3) + 8, EASE);
  const toolbarOut = prog(f, recap, recap + B(1));

  const cur: CursorKey[] = [
    { f: 0, ...w(560, 700) },
    { f: t(0) + B(1.0), ...w(rect.x0, rect.y0), shape: "cross" },
    { f: t(0) + B(1.2), ...w(rect.x0, rect.y0), click: true },
    { f: t(0) + B(2.6), ...w(rect.x1, rect.y1) },
    { f: t(1) + B(1.0), ...w(arrow.x0, arrow.y0) },
    { f: t(1) + B(1.2), ...w(arrow.x0, arrow.y0), click: true },
    { f: t(1) + B(2.4), ...w(arrow.x1, arrow.y1) },
    { f: t(2) + B(1.0), ...w(steps[0].x - 30, steps[0].y - 30), shape: "arrow" },
    { f: t(2) + B(1.2), ...w(steps[0].x, steps[0].y), click: true },
    { f: t(2) + B(1.9), ...w(steps[1].x, steps[1].y), click: true },
    { f: t(2) + B(2.6), ...w(steps[2].x, steps[2].y), click: true },
    { f: t(3) + B(1.0), ...w(text.x, text.y + 16), shape: "ibeam" },
    { f: t(3) + B(1.2), ...w(text.x, text.y + 16), click: true },
    { f: t(3) + B(3.4), ...w(text.x + 30, text.y + 70), shape: "arrow" },
    { f: t(4) + B(1.0), ...w(blur.x0, blur.y0), shape: "cross" },
    { f: t(4) + B(1.2), ...w(blur.x0, blur.y0), click: true },
    { f: t(4) + B(2.6), ...w(blur.x1, blur.y1) },
    { f: recap + B(1.5), ...w(1260, 820), shape: "arrow" },
  ];

  return (
    <Stage>
      <Camera cam={cam}>
        <DecorPages
          items={[
            { x: -260, y: 80, w: 520, r: -4 },
            { x: -200, y: 620, w: 460, r: 3 },
            { x: 1660, y: 60, w: 500, r: 4 },
            { x: 1700, y: 600, w: 480, r: -3 },
            { x: 700, y: -330, w: 520, r: 2 },
            { x: 760, y: 960, w: 460, r: -2 },
          ]}
        />
        <div style={{ position: "absolute", left: O.x, top: O.y }}>
          <CaptureCard s={s} width={PAGE.w} />
        </div>
        <Cursor keys={cur} hideAfter={recap + B(1.6)} />
      </Camera>

      {/* overlay toolbar pinned to the screen so the tool switch always reads */}
      <div style={{ position: "absolute", left: 960 - TOOLBAR_W / 2, top: 870, opacity: 1 - toolbarOut }}>
        <OverlayToolbar active={active} show={prog(f, 0, 10)} />
      </div>

      {copy.features.map((c, i) => (
        <CaptionPill key={i} text={c[0]} accent={c[1]} from={t(i) + B(0.3)} to={t(i + 1) + (i === FOCUS.length - 1 ? 0 : 2)} bottom={34} />
      ))}
      <CaptionPill text={copy.featuresRecap[0]} accent={copy.featuresRecap[1]} from={recap + B(0.4)} to={end + 8} bottom={34} />
    </Stage>
  );
};
