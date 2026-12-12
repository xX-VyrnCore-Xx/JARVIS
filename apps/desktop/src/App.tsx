import { visibleInterval } from "./core/visibleInterval";
import { useEffect, useMemo, useRef, useState } from "react";
import { applyPrefs, effectiveTheme, MAX_SCALE, MIN_SCALE, parsePrefs, THEME_LABELS, THEMES, type Prefs, type ThemeName } from "./theme";
import { Palette, type Command } from "./ui/Palette";
import { useCore } from "./core/useCore";
import type { CoreBridge } from "./core/types";
import { CoreScreen } from "./screens/CoreScreen";
import { Workspace } from "./screens/Workspace";
import { ControlCenter, NAV } from "./screens/ControlCenter";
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
  const [prefs, setPrefs] = useState(loadPrefs);
  const [systemLight, setSystemLight] = useState(() => typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: light)").matches);
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const m = matchMedia("(prefers-color-scheme: light)");
    const on = () => setSystemLight(m.matches);
    m.addEventListener?.("change", on);
    return () => m.removeEventListener?.("change", on);
  }, []);
  useEffect(() => applyPrefs(document.documentElement, { ...prefs, theme: effectiveTheme(prefs, systemLight) }), [prefs, systemLight]);
  const changePrefs = (next: Prefs) => {
    setPrefs(next);
    try { localStorage.setItem(KEY, JSON.stringify(next)); } catch { /* the choice lasts until the window closes */ }
  };
  const [palette, setPalette] = useState(false);
  useEffect(() => {
    const on = (e: KeyboardEvent) => { if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === "k") { e.preventDefault(); setPalette((o) => !o); } };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, []);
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
  useEffect(() => { const i = visibleInterval(() => setNow(Date.now()), 1000); return () => clearInterval(i); }, []);
  const core = useMemo(() => <CoreScreen bridge={bridge} view={view} link={link} now={now} facts={facts} host={host} captions={captions} reducedMotion={prefs.reducedMotion} onDecide={decide} onCancel={cancel} onWorkspace={() => setSurface("workspace")} onControl={() => setSurface("control")} onOpen={(id) => { window.location.hash = `#sec-${id}`; setSurface("control"); }} />,
    [bridge, view, link, now, facts, host, captions, prefs.reducedMotion, decide, cancel]);
  const commands: Command[] = [
    { id: "go-core", group: "Go to", label: "JARVIS", run: () => setSurface("core") },
    { id: "go-workspace", group: "Go to", label: "Workspace (chat, files, activity)", run: () => setSurface("workspace") },
    ...NAV.map(([id, label]): Command => ({ id: `go-${id}`, group: "Control Center", label, run: () => { window.location.hash = `#sec-${id}`; setSurface("control"); } })),
    ...(Object.keys(THEMES) as ThemeName[]).map((n): Command => ({ id: `theme-${n}`, group: "Theme", label: THEME_LABELS[n], run: () => changePrefs({ ...prefs, theme: n, followSystem: false }) })),
    { id: "theme-system", group: "Theme", label: "Follow the system", run: () => changePrefs({ ...prefs, followSystem: true }) },
    { id: "text-bigger", group: "Text size", label: "Larger text", run: () => changePrefs({ ...prefs, textScale: Math.min(MAX_SCALE, Math.round((prefs.textScale + 0.1) * 100) / 100) }) },
    { id: "text-smaller", group: "Text size", label: "Smaller text", run: () => changePrefs({ ...prefs, textScale: Math.max(MIN_SCALE, Math.round((prefs.textScale - 0.1) * 100) / 100) }) },
    { id: "text-reset", group: "Text size", label: "Normal text size", run: () => changePrefs({ ...prefs, textScale: 1 }) },
    { id: "motion", group: "Motion", label: prefs.reducedMotion ? "Allow motion" : "Reduce motion", run: () => changePrefs({ ...prefs, reducedMotion: !prefs.reducedMotion }) },
  ];
  const overlay = palette ? <Palette commands={commands} onClose={() => setPalette(false)} /> : null;
  if (surface === "control") {
    return <>{overlay}<ControlCenter bridge={bridge} view={view} host={host} now={now} onDecide={decide} onBack={() => setSurface("core")} onCancel={cancel} prefs={prefs} onPrefs={changePrefs} /></>;
  }
  if (surface === "workspace") {
    return <>{overlay}<Workspace bridge={bridge} view={view} now={now} onBack={() => setSurface("core")} onDecide={decide} onCancel={cancel} /></>;
  }
  return <>{overlay}{core}</>;
}
