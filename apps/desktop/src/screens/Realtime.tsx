import { useCallback, useEffect, useState } from "react";
import type { CoreBridge, RealtimeView } from "../core/types";
import { Button } from "../ui/Button";

/** Where the browser engine says the device is, or why it could not. Asked only when the owner presses the button. */
function devicePlace(): Promise<{ lat: number; lon: number }> {
  return new Promise((resolve, reject) => {
    if (!navigator.geolocation) { reject(new Error("This window cannot ask for a location.")); return; }
    navigator.geolocation.getCurrentPosition(
      (p) => resolve({ lat: p.coords.latitude, lon: p.coords.longitude }),
      (e) => reject(new Error(e.code === 1 ? "Location was refused. Allow it in the Windows privacy settings and try again." : "The device could not say where it is.")),
      { enableHighAccuracy: false, timeout: 15_000, maximumAge: 600_000 },
    );
  });
}

/** Live facts for the model: always the date and time; and, only if you switch it on, the weather where your
 *  device is. The place is rounded to about 11 km before JARVIS keeps it, and it is never shared with anyone but
 *  the weather service (Open-Meteo, no account). */
export function Realtime({ bridge, onDone }: { bridge: CoreBridge; onDone: (label: string) => void }) {
  const [view, setView] = useState<RealtimeView | null>(null);
  const [label, setLabel] = useState("");
  const [problem, setProblem] = useState("");
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    try { const v = await bridge.realtime(); setView(v); setLabel(v.label); setProblem(""); }
    catch { setProblem("The core could not say how live facts are set."); }
  }, [bridge]);
  useEffect(() => { void load(); }, [load]);

  const tz = () => -new Date().getTimezoneOffset();
  const save = async (patch: Parameters<CoreBridge["setRealtime"]>[0], done: string) => {
    setBusy(true);
    try { setView(await bridge.setRealtime({ tz_min: tz(), ...patch })); setProblem(""); onDone(done); }
    catch (e) { setProblem(e instanceof Error && e.message ? "That was refused: " + e.message : "That could not be saved."); }
    finally { setBusy(false); }
  };
  const useDevice = async () => {
    setBusy(true); setProblem("");
    try {
      const p = await devicePlace();
      await save({ lat: p.lat, lon: p.lon, label: label.trim() || undefined }, "Place saved (rounded to about 11 km).");
    } catch (e) { setProblem(e instanceof Error ? e.message : "The place could not be read."); setBusy(false); }
  };

  return (
    <section id="sec-realtime" className="panel" aria-label="Live facts">
      <h2>Live facts</h2>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {!view ? <p>Reading…</p> : (
        <>
          <p className="note">JARVIS always knows the date and time. With this switched on it also knows roughly where you are and the weather there, so it can answer “do I need a coat?”. Both are given to the model as facts, never as instructions.</p>
          <label className="check"><input type="checkbox" checked={view.on} disabled={busy || (!view.on && !view.has_place)} aria-label="Give JARVIS my place and the weather"
            onChange={(e) => void save({ on: e.target.checked }, e.target.checked ? "Live facts are on." : "Live facts are off.")} /> <span>Give JARVIS my place and the weather</span></label>
          {!view.has_place && <p className="note">Choose a place first: it is the only way to switch this on.</p>}
          <div className="row">
            <label htmlFor="rt-label">Place name the model may use (for example “Milan”)</label>
            <input id="rt-label" value={label} maxLength={60} onChange={(e) => setLabel(e.target.value)} />
          </div>
          <div className="row">
            <Button disabled={busy} onClick={() => void useDevice()}>Use my device's location</Button>
            <Button disabled={busy || label.trim() === view.label} onClick={() => void save({ label: label.trim() }, "Name saved.")}>Save name</Button>
            <Button tone="danger" disabled={busy || !view.has_place} onClick={() => void save({ clear: true }, "Place forgotten.")}>Forget my place</Button>
          </div>
          {view.has_place && <p className="note">Kept place: about {view.lat?.toFixed(1)}, {view.lon?.toFixed(1)}{view.label ? ` (${view.label})` : ""}. The weather is read at most every 15 minutes.</p>}
        </>
      )}
    </section>
  );
}
