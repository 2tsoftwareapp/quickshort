import React, { createContext, useContext } from "react";
import { AbsoluteFill, Audio, interpolate, Sequence, staticFile, useCurrentFrame } from "remotion";
import { BpmContext, beatsToFrames, EASE, FPS, K, lerp, prog } from "./core";
import { Sfx } from "./kit/motion";

/** All on-screen copy for an episode. `[plain, accent]` pairs render as a CaptionPill. */
export type Line = [string, string];
export type EpisodeCopy = {
  verbs: [string, string, string]; // cold open
  promise: string;
  roller: string[]; // last item is what the episode is about
  hook: Line;
  features: Line[];
  featuresRecap: Line;
  share: { label: string; caption: Line }[];
  shareRecap: Line;
  tray: Line;
  wall: Line;
  facts: { big: string; label: string }[]; // exactly four, shown as a 2×2 bento
  tagline: Line;
  platforms: string[];
  license: string;
  url: string;
  shareLink: string;
};

/** How a scene arrives over the previous one's tail (`crossfade` frames). */
export type Enter = "fade" | "whip" | "zoom" | "cut";
export type SceneSpec = { id: string; beats: number; Scene: React.FC; enter?: Enter };

/**
 * Music bed. `offset` (s) skips the track's lead-in so its beat grid lands on
 * frame 0; `splice` jumps back `to` (s) at `at` (s) with a one-beat crossfade,
 * so a short track covers a longer film without an audible loop seam. Pick
 * both on downbeats a whole number of phrases apart.
 */
export type Music = { src: string; volume?: number; offset?: number; splice?: { at: number; to: number } };

export type Episode = {
  id: string;
  bpm: number;
  music?: Music;
  crossfade: number; // frames two neighbouring scenes overlap
  copy: EpisodeCopy;
  scenes: SceneSpec[];
};

const EpisodeContext = createContext<Episode | null>(null);
export const useEpisode = () => {
  const e = useContext(EpisodeContext);
  if (!e) throw new Error("useEpisode() outside <KeynoteEpisode>");
  return e;
};

export const layoutEpisode = (e: Episode) => {
  let at = 0;
  return e.scenes.map((s) => {
    const dur = beatsToFrames(e.bpm, s.beats);
    const item = { ...s, start: at, dur };
    at += dur;
    return item;
  });
};

export const episodeFrames = (e: Episode) => layoutEpisode(e).reduce((a, s) => a + s.dur, 0);

const SceneIn: React.FC<{ frames: number; enter: Enter; children: React.ReactNode }> = ({ frames, enter, children }) => {
  const f = useCurrentFrame();
  if (frames <= 0 || enter === "cut") return <AbsoluteFill>{children}</AbsoluteFill>;
  const t = prog(f, 0, frames, EASE);
  if (enter === "whip") {
    // fast lateral push with motion blur; the outgoing scene stays underneath
    return (
      <AbsoluteFill style={{ opacity: Math.min(1, t * 2.2), transform: `translateX(${(1 - t) * 420}px) scale(${lerp(1.04, 1, t)})`, filter: `blur(${(1 - t) * 26}px)` }}>
        {children}
      </AbsoluteFill>
    );
  }
  if (enter === "zoom") {
    return <AbsoluteFill style={{ opacity: t, transform: `scale(${lerp(1.18, 1, t)})`, filter: `blur(${(1 - t) * 18}px)` }}>{children}</AbsoluteFill>;
  }
  return <AbsoluteFill style={{ opacity: t }}>{children}</AbsoluteFill>;
};

const MusicBed: React.FC<{ m: Music; total: number; bpm: number }> = ({ m, total, bpm }) => {
  const vol = m.volume ?? 0.6;
  const off = Math.round((m.offset ?? 0) * FPS);
  const env = (f: number) => interpolate(f, [0, 8, total - 50, total - 2], [0, vol, vol, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (!m.splice) return <Audio src={staticFile(m.src)} startFrom={off} loop volume={env} />;
  const xf = beatsToFrames(bpm, 1);
  const cut = Math.round(m.splice.at * FPS) - off; // film frame where the jump lands
  const back = Math.round(m.splice.to * FPS);
  return (
    <>
      <Sequence durationInFrames={cut + xf} layout="none" name="music">
        <Audio src={staticFile(m.src)} startFrom={off} volume={(f) => env(f) * (1 - prog(f, cut - xf, cut + xf, (x) => x))} />
      </Sequence>
      <Sequence from={cut - xf} layout="none" name="music (spliced)">
        <Audio src={staticFile(m.src)} startFrom={back - xf} volume={(f) => env(f + cut - xf) * prog(f, 0, 2 * xf, (x) => x)} />
      </Sequence>
    </>
  );
};

export const KeynoteEpisode: React.FC<{ episode: Episode }> = ({ episode }) => {
  const scenes = layoutEpisode(episode);
  const total = episodeFrames(episode);
  return (
    <BpmContext.Provider value={episode.bpm}>
      <EpisodeContext.Provider value={episode}>
        <AbsoluteFill style={{ background: K.bg }}>
          {episode.music && <MusicBed m={episode.music} total={total} bpm={episode.bpm} />}
          {scenes.map((s, i) => {
            const last = i === scenes.length - 1;
            return (
              <React.Fragment key={s.id}>
                <Sequence name={s.id} from={s.start} durationInFrames={s.dur + (last ? 0 : episode.crossfade)}>
                  <SceneIn frames={i === 0 ? 0 : episode.crossfade} enter={s.enter ?? "fade"}>
                    <s.Scene />
                  </SceneIn>
                </Sequence>
                {(s.enter === "whip" || s.enter === "zoom") && <Sfx at={s.start - 6} name="whoosh" volume={0.5} />}
              </React.Fragment>
            );
          })}
        </AbsoluteFill>
      </EpisodeContext.Provider>
    </BpmContext.Provider>
  );
};
