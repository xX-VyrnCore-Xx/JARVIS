import { useEffect, useMemo, useRef, useState } from "react";
import { applyPrefs, parsePrefs, type Prefs } from "./theme";
import { useCore } from "./core/useCore";
import type { CoreBridge } from "./core/types";
import { CoreScreen } from "./screens/CoreScreen";
import { useHost } from "./core/useHost";
import { useAvatarFacts } from "./avatar/Avatar";
import { eventsBetween } from "./avatar/fromCore";
import type { AvatarEvent } from "./avatar/machine";
import { EMPTY, type View } from "./core/state";

const KEY = "jarvis.prefs";

function loadPrefs(): Prefs {
  const system = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  try { return parsePrefs(JSON.parse(localStorage.getItem(KEY) ?? "null"), system); }
  catch { return parsePrefs(null, system); }
}

export function App({ bridge }: { bridge: CoreBridge }) {
  const [prefs] = useState(loadPrefs);
  useEffect(() => applyPrefs(document.documentElement, prefs), [prefs]);
  const { view, link, decide, cancel } = useCore(bridge);
  const host = useHost(bridge);
  // Typed avatar events derived from what the core reported, one batch per change of the view.
  const [events, setEvents] = useState<AvatarEvent[]>([]);
  const prev = useRef<View>(EMPTY);
  useEffect(() => {
    const e = eventsBetween(prev.current, view);
    prev.current = view;
    if (e.length) setEvents((all) => [...all, ...e]);
  }, [view]);
  const facts = useAvatarFacts(events);
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(i); }, []);
  return useMemo(() => <CoreScreen view={view} link={link} now={now} facts={facts} host={host} reducedMotion={prefs.reducedMotion} onDecide={decide} onCancel={cancel} />,
    [view, link, now, facts, host, prefs.reducedMotion, decide, cancel]);
}
