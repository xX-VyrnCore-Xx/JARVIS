import { useEffect, useMemo, useState } from "react";
import { applyPrefs, parsePrefs, type Prefs } from "./theme";
import { useCore } from "./core/useCore";
import type { CoreBridge } from "./core/types";
import { CoreScreen } from "./screens/CoreScreen";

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
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(i); }, []);
  return useMemo(() => <CoreScreen view={view} link={link} now={now} onDecide={decide} onCancel={cancel} />,
    [view, link, now, decide, cancel]);
}
