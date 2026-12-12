import { useCallback, useEffect, useRef, useState } from "react";
import { applyFrame, EMPTY, fromSnapshot, type View } from "./state";
import { CursorRefused, type CoreBridge } from "./types";

export type Link = "connecting" | "live" | "reconnecting";

/** Keeps a [`View`] in step with the core: a snapshot, then a stream from the snapshot's cursor. After a
 *  lost connection it resumes from the last cursor it applied; it takes a new snapshot when the core
 *  refuses the cursor or when an event says the view is out of date (approvals, incidents, new tasks). */
export function useCore(bridge: CoreBridge, retryMs = 1000) {
  const [view, setView] = useState<View>(EMPTY);
  const [link, setLink] = useState<Link>("connecting");
  const viewRef = useRef(view);
  const refresh = useRef<() => void>(() => {});

  useEffect(() => {
    let alive = true;
    let ctl = new AbortController();
    let refreshAsked = false;
    const set = (v: View) => { viewRef.current = v; if (alive) setView(v); };
    const sleep = () => new Promise((r) => setTimeout(r, retryMs));
    refresh.current = () => { refreshAsked = true; ctl.abort(); };
    (async () => {
      let needSnapshot = true;
      while (alive) {
        if (needSnapshot) {
          try {
            const snapshot = fromSnapshot(await bridge.snapshot());
            set({ ...snapshot, voiceError: viewRef.current.voiceError });
            needSnapshot = false;
          }
          catch { if (alive) setLink("reconnecting"); await sleep(); continue; }
        }
        ctl = new AbortController();
        if (alive) setLink("live");
        try {
          await bridge.subscribe(viewRef.current.cursor, (f) => {
            const next = applyFrame(viewRef.current, f);
            set(next);
            if (next.stale) ctl.abort();
          }, ctl.signal);
        } catch (e) {
          if (e instanceof CursorRefused) needSnapshot = true;
          if (alive) setLink("reconnecting");
          await sleep();
          continue;
        }
        if (!alive) break;
        if (viewRef.current.stale || refreshAsked) { needSnapshot = true; refreshAsked = false; continue; }
        setLink("reconnecting"); // the stream ended by itself: resume from the cursor
        await sleep();
      }
    })();
    return () => { alive = false; ctl.abort(); };
  }, [bridge, retryMs]);

  const decide = useCallback(async (id: string, grant: boolean) => {
    await bridge.decideApproval(id, grant);
    refresh.current();
  }, [bridge]);
  const cancel = useCallback(async (id: string) => {
    await bridge.cancelTask(id);
    refresh.current();
  }, [bridge]);
  return { view, link, decide, cancel };
}

/** What to tell the owner when the link to the core stays down: after a few seconds, the end of the core's log.
 *  Empty while the link is live (or when this app has no log to read). */
export function useCoreProblem(bridge: CoreBridge | undefined, link: Link, afterMs = 6000): string {
  const [text, setText] = useState("");
  useEffect(() => {
    const read = bridge?.coreLog?.bind(bridge);
    if (link === "live" || !read) { setText(""); return; }
    let alive = true;
    const t = setTimeout(() => {
      void read().then((log) => { if (alive) setText(log.trim() ? `The core is not answering. Its last words: ${log.trim()}` : "The core is not answering and has said nothing yet. It may still be starting."); }).catch(() => {});
    }, afterMs);
    return () => { alive = false; clearTimeout(t); };
  }, [bridge, link, afterMs]);
  return text;
}
