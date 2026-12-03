# demo/

Scripted product demo, rendered as a pure CSS keyframe timeline
(`index.html`, ~18s at 1600x900) and recorded headless.

The landing page video no longer comes from here: `docs/assets/demo.mp4`
and `demo.webm` are the keynote film in
[`appshot-video/src/keynote`](../appshot-video/src/keynote/README.md).
This timeline is kept for reference and records into `demo/out/` only:

```bash
npx playwright install ffmpeg   # once — playwright needs its own ffmpeg
NODE_PATH=$(npm root -g) node demo/record.mjs
```
