import type { Episode } from "../episode";
import { ColdOpen, COLD_OPEN_BEATS } from "../scenes/ColdOpen";
import { End, END_BEATS } from "../scenes/End";
import { Facts, FACTS_BEATS } from "../scenes/Facts";
import { Hook } from "../scenes/Hook";
import { Intro } from "../scenes/Intro";
import { Markup, MARKUP_BEATS } from "../scenes/Markup";
import { Share, SHARE_BEATS } from "../scenes/Share";
import { Tray, TRAY_BEATS } from "../scenes/Tray";
import { Wall, WALL_BEATS } from "../scenes/Wall";

// Episode "Markup" — the roller lands on the last item, so a new episode is
// mostly: reorder `roller`, swap the feature scene(s) and the copy.
// All on-screen copy is English.
export const markupEpisode: Episode = {
  id: "Keynote-Markup",
  bpm: 115, // measured from upbeat-corporate.mp3 (114.8)
  music: {
    src: "music/upbeat-corporate.mp3",
    volume: 0.5,
    offset: 0.105, // first beat of the track lands on frame 0
    splice: { at: 33.496, to: 16.8 }, // downbeat of bar 17 → bar 9 (8 bars back)
  },
  crossfade: 8,
  copy: {
    verbs: ["Capture.", "Mark up.", "Share."],
    promise: "One shortcut.",
    roller: ["Region capture", "Scrolling capture", "Screen recording", "Text recognition", "Share links", "Pin to screen", "Markup"],
    hook: ["Press the hotkey.", "Drag to capture."],
    // order matches the tools in scenes/Markup.tsx: rect, arrow, steps, text, blur
    features: [
      ["Box it in,", "keep the focus."],
      ["Arrows", "point the way."],
      ["Number", "every step."],
      ["Type a note", "right on the shot."],
      ["Blur", "anything sensitive."],
    ],
    featuresRecap: ["Every stroke", "stays editable."],
    share: [
      { label: "Save & copy", caption: ["Press Enter —", "saved and copied."] },
      { label: "Share link", caption: ["Share it", "with a single link."] },
      { label: "OCR", caption: ["Recognize text,", "word by word."] },
      { label: "Pin", caption: ["Pin it", "above every window."] },
    ],
    shareRecap: ["Captured.", "Ready to use."],
    wall: ["Every capture,", "ready to share."],
    tray: ["Always ready", "in your menu bar."],
    facts: [
      { big: "Rust", label: "Native all the way down. No Electron, no runtime." },
      { big: "3 OS", label: "macOS, Windows and Linux — Wayland included." },
      { big: "OCR", label: "On-device text recognition, word by word." },
      { big: "MIT", label: "Free and open source." },
    ],
    tagline: ["Capture, mark up, share —", "one shortcut."],
    platforms: ["macOS", "Windows", "Linux"],
    license: "Free & open source",
    url: "github.com/2tsoftwareapp/quickshort",
    shareLink: "share.2tsoftware.app/s/9f3c1a7e…", // real host, illustrative id
  },
  scenes: [
    { id: "cold-open", beats: COLD_OPEN_BEATS, Scene: ColdOpen },
    { id: "intro", beats: 7, Scene: Intro, enter: "cut" },
    { id: "hook", beats: 10, Scene: Hook },
    { id: "markup", beats: MARKUP_BEATS, Scene: Markup },
    { id: "share", beats: SHARE_BEATS, Scene: Share, enter: "whip" },
    { id: "wall", beats: WALL_BEATS, Scene: Wall, enter: "whip" },
    { id: "tray", beats: TRAY_BEATS, Scene: Tray },
    { id: "facts", beats: FACTS_BEATS, Scene: Facts, enter: "zoom" },
    { id: "end", beats: END_BEATS, Scene: End, enter: "zoom" },
  ],
};
