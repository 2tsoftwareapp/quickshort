import { Composition } from "remotion";
import { appConfig } from "./app-config";
import { ProductDemo, DEMO_DURATION } from "./ProductDemo";
import { KeynoteEpisode, episodeFrames } from "./keynote/episode";
import { FPS, H, W } from "./keynote/core";
import { markupEpisode } from "./keynote/episodes/markup";
import "./styles.css";

// Episodes hold components, which Remotion can't serialize as props, so each
// one gets its own zero-prop wrapper component.
const EPISODES = [markupEpisode].map((ep) => ({ ep, Comp: () => <KeynoteEpisode episode={ep} /> }));

export const RemotionRoot: React.FC = () => {
  return (
    <>
      <Composition
        id="ProductDemo"
        component={ProductDemo}
        durationInFrames={DEMO_DURATION}
        fps={appConfig.video.fps}
        width={appConfig.video.width}
        height={appConfig.video.height}
      />
      {EPISODES.map(({ ep, Comp }) => (
        <Composition
          key={ep.id}
          id={ep.id}
          component={Comp}
          durationInFrames={episodeFrames(ep)}
          fps={FPS}
          width={W}
          height={H}
        />
      ))}
    </>
  );
};
