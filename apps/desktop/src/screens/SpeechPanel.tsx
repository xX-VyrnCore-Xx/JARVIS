import { useEffect, useState } from "react";
import type { CoreBridge } from "../core/types";
import { Button } from "../ui/Button";

/** Choose the voice JARVIS speaks with and how fast; "Preview" says one fixed sentence so a voice can be
 *  heard before it is kept. Nothing typed here is ever spoken. */
export function SpeechPanel({ bridge }: { bridge: CoreBridge }) {
  const [voices, setVoices] = useState<{ name: string; lang: string }[]>([]);
  const [now, setNow] = useState<{ voice: string | null; rate: number } | null>(null);
  const [note, setNote] = useState("");
  useEffect(() => {
    let live = true;
    void Promise.all([bridge.speech(), bridge.voices()]).then(([s, v]) => { if (live) { setNow(s); setVoices(v); } }, () => { if (live) setNote("The voice settings could not be read."); });
    return () => { live = false; };
  }, [bridge]);
  const change = async (c: { voice?: string; rate?: number }) => {
    try { setNow(await bridge.setSpeech(c)); setNote(""); } catch { setNote("The change was refused."); }
  };
  const preview = async () => {
    try { await bridge.previewVoice(); setNote(""); } catch { setNote("No voice is available to preview."); }
  };
  if (!now) return note ? <p className="problem">{note}</p> : <p>Reading the voice settings…</p>;
  return (
    <div className="voice" aria-label="Speaking voice">
      <h3>Speaking voice</h3>
      <p className="note">{voices.length === 0 ? "This system lists no voices; the default one is used." : "Choose a voice and listen to it before keeping it."}</p>
      <div className="row">
        <label>Voice{" "}
          <select value={now.voice ?? ""} onChange={(e) => void change({ voice: e.target.value })}>
            <option value="">System default</option>
            {voices.map((v) => <option key={v.name} value={v.name}>{v.name} ({v.lang})</option>)}
          </select>
        </label>
        <label>Speed{" "}
          <input type="range" min={80} max={300} step={5} value={now.rate} onChange={(e) => setNow({ ...now, rate: Number(e.target.value) })} onPointerUp={() => void change({ rate: now.rate })} onKeyUp={() => void change({ rate: now.rate })} aria-valuetext={`${now.rate} words per minute`} />
        </label>
        <Button onClick={() => void preview()}>Preview</Button>
      </div>
      {note && <p role="alert" className="problem">{note}</p>}
    </div>
  );
}
