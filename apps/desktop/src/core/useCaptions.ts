import { visibleInterval } from "./visibleInterval";
import { useEffect, useState } from "react";
import type { CoreBridge } from "./types";

/** What the assistant said aloud, as text, newest last. Everything spoken has a caption, so a person who
 *  cannot hear (or has the sound off) loses nothing. Kept short; the conversation holds the full text. */
export function useCaptions(bridge: CoreBridge, everyMs = 1000, keep = 3): string[] {
  const [lines, setLines] = useState<string[]>([]);
  useEffect(() => {
    let alive = true;
    let last = 0;
    const poll = () =>
      bridge.captions(last).then(
        (r) => {
          if (!alive) return;
          // A core that restarted counts from the start again: read from the beginning.
          if (r.last < last) { last = 0; setLines([]); return; }
          last = r.last;
          if (r.captions.length) setLines((old) => [...old, ...r.captions.map((c) => c.text)].slice(-keep));
        },
        () => {},
      );
    void poll();
    const id = visibleInterval(poll, everyMs);
    return () => { alive = false; clearInterval(id); };
  }, [bridge, everyMs, keep]);
  return lines;
}
