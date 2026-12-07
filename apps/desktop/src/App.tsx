import { useEffect, useMemo, useRef, useState } from "react";
import { applyPrefs, parsePrefs, type Prefs } from "./theme";
import { useCore } from "./core/useCore";
import type { CoreBridge } from "./core/types";
import { CoreScreen } from "./screens/CoreScreen";
import { Workspace } from "./screens/Workspace";
import { ControlCenter } from "./screens/ControlCenter";
import { useHost } from "./core/useHost";
import { useCaptions } from "./core/useCaptions";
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
  const [surface, setSurface] = useState<"core" | "workspace" | "control">("core");
  const host = useHost(bridge);
  const captions = useCaptions(bridge);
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
  const core = useMemo(() => <CoreScreen bridge={bridge} view={view} link={link} now={now} facts={facts} host={host} captions={captions} reducedMotion={prefs.reducedMotion} onDecide={decide} onCancel={cancel} onWorkspace={() => setSurface("workspace")} onControl={() => setSurface("control")} />,
    [bridge, view, link, now, facts, host, captions, prefs.reducedMotion, decide, cancel]);
  if (surface === "control") {
    return <ControlCenter bridge={bridge} view={view} host={host} now={now} onDecide={decide} onBack={() => setSurface("core")} onCancel={cancel} />;
  }
  if (surface === "workspace") {
    return <Workspace bridge={bridge} view={view} now={now} onBack={() => setSurface("core")} onDecide={decide} onCancel={cancel} />;
  }
  return core;
}
