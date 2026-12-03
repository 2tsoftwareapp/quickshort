# Keynote episodes

Apple-keynote style product films (night cold open, light stage, virtual
camera, caption pills, beat-synced cuts and sound effects). One episode = one feature group; the intro roller spins
through all features and lands on the episode's topic, so episodes read as a
series.

```bash
npm run dev               # Remotion Studio → pick "Keynote-Markup"
npm run preview:keynote   # 540p draft for timing only — not for judging quality
npm run build:keynote     # 1080p, lossless PNG frames, CRF 16 → out/Keynote-Markup.mp4
npm run build:keynote:4k  # 2160p, same settings → out/Keynote-Markup-4k.mp4
```

## Publishing to the landing page

From the repo root, after `build:keynote`:

```bash
S=appshot-video/out/Keynote-Markup.mp4
ffmpeg -y -i $S -c:v libx264 -preset slow -crf 22 -pix_fmt yuv420p -c:a aac -b:a 160k -movflags +faststart docs/assets/demo.mp4
ffmpeg -y -i $S -c:v libvpx-vp9 -b:v 0 -crf 32 -row-mt 1 -pix_fmt yuv420p -c:a libopus -b:a 128k docs/assets/demo.webm
ffmpeg -y -ss 50.5 -i $S -frames:v 1 -q:v 3 docs/assets/demo-poster.jpg
```

## Layout

| Path | What |
|---|---|
| `core.ts` | canvas size, colours, Inter, beat grid (`useBeat`), easing, `track()` keyframes |
| `episode.tsx` | `Episode` type, scene layout in beats, scene entrances, music bed (offset + splice) |
| `kit/motion.tsx` | `Stage` (light/dark + ambient glow), `Camera`/`useCam`, `CaptionPill`, `LogoLockup`, `WordRoller`, `Cursor`, `Keycap`, `GradText`, `Sfx` |
| `kit/devices.tsx` | `Laptop` (notch), `Wallpaper`, `MenuBar` + tray icon, `MockWindow`, `Scaled` |
| `kit/capture.tsx` | `MockPage` (the captured dashboard, all coordinates in `PAGE`), `MarkupLayer`, `OverlayToolbar` |
| `scenes/*` | ColdOpen → Intro → Hook → Markup → Share → Wall → Tray → Facts → End |
| `episodes/markup.ts` | the "Markup" episode: copy, BPM, music, scene order |

## Timing

Everything is measured in beats: `const B = useBeat(); B(2.5)` is 2.5 beats in
frames at the episode's `bpm`. Scene lengths are beats too, so swapping the
track only means changing `bpm` (and `music`). `upbeat-corporate.mp3` measures
~115 BPM; check a new track before relying on the cut points.

## Music, transitions, sound

- `music.offset` (seconds) skips the track's lead-in so its first beat lands on
  frame 0. `music.splice: { at, to }` jumps from second `at` back to second `to`
  with a one-beat crossfade — use downbeats so the loop is seamless. The bed
  fades in over 8 frames and out over the last 50.
- `enter` on a scene: `"fade"` (default cross-fade), `"whip"` (blurred slide from
  the right), `"zoom"` (blurred push-in) or `"cut"`. Whip and zoom add a whoosh.
- `<Sfx at={frame} name="click|key|whoosh|impact|pop|riser" />` plays a file from
  `public/sfx/`. `Cursor` clicks and `Keycap` presses already make their own sound.

## Camera

`useCam([{ f, x, y, s, rx, ry }, …])` — `x,y` is the world point at screen
centre, `s` the zoom, `rx/ry` tilt in degrees; missing values carry forward and
each segment eases in-out. A key with only `f` holds the previous pose.

## New episode

1. Copy `episodes/markup.ts`, reorder `roller` so the new topic is last, rewrite the copy.
2. Reuse `ColdOpen`, `Intro`, `Hook`, `Wall`, `Tray`, `Facts`, `End` as-is; write the feature
   scene(s) the way `Markup.tsx` / `Share.tsx` are written.
3. Add the episode to `EPISODES` in `src/Root.tsx`.

All on-screen copy is English, including the mock UI (dashboard, menu bar,
toasts). Keep new episodes English-only.

`copy.shareLink` uses the real share host (`share.2tsoftware.app`) with an
illustrative id.
