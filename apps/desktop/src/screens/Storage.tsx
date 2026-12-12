import { useCallback, useEffect, useState } from "react";
import type { CoreBridge, ModelsView, StorageView } from "../core/types";
import { Button } from "../ui/Button";
import { DecisionDialog } from "../ui/Dialog";

/** Bytes in words a person reads: 1.2 MB, 340 KB. */
export function sizeWords(n: number): string {
  if (n < 1_000) return `${n} B`;
  if (n < 1_000_000) return `${Math.round(n / 1_000)} KB`;
  if (n < 1_000_000_000) return `${(n / 1_000_000).toFixed(n < 10_000_000 ? 1 : 0)} MB`;
  return `${(n / 1_000_000_000).toFixed(1)} GB`;
}

type Pending = { kind: "clear"; id: string; title: string; note: string } | { kind: "model"; id: string; title: string };

/** What JARVIS keeps on this PC that can safely go: leftovers, old file versions, command results and voice
 *  models you do not use. Each one shows its size, and nothing is deleted without a confirmation. Your own files
 *  are never listed here. */
export function Storage({ bridge, onDone }: { bridge: CoreBridge; onDone: (label: string) => void }) {
  const [view, setView] = useState<StorageView | null>(null);
  const [models, setModels] = useState<ModelsView | null>(null);
  const [ask, setAsk] = useState<Pending | null>(null);
  const [problem, setProblem] = useState("");
  const load = useCallback(async () => {
    try { setView(await bridge.storage()); setModels(await bridge.models()); setProblem(""); }
    catch { setProblem("The core could not say what is stored."); }
  }, [bridge]);
  useEffect(() => { void load(); }, [load]);

  const confirm = async () => {
    const a = ask; setAsk(null);
    if (!a) return;
    try {
      if (a.kind === "clear") { const r = await bridge.storageClear(a.id); onDone(`Cleared ${a.title.toLowerCase()}: ${sizeWords(r.freed)} freed.`); }
      else { await bridge.removeModel(a.id); onDone(`Removed ${a.title}.`); }
    } catch { setProblem("That could not be cleared. If a download is running, wait for it to finish."); }
    await load();
  };

  const installed = models?.models.filter((m) => m.state === "installed") ?? [];
  const reclaim = (view?.items.reduce((n, i) => n + i.bytes, 0) ?? 0) + installed.reduce((n, m) => n + m.bytes, 0);
  return (
    <section id="sec-storage" className="panel" aria-label="Storage">
      <h2>Storage</h2>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {!view ? <p>Reading what is stored…</p> : (
        <>
          <p><strong>{sizeWords(view.data_bytes)}</strong> <span className="note">is JARVIS's own data folder. You can clear about {sizeWords(reclaim)} of it without losing anything of yours.</span></p>
          <ul className="slots" aria-label="Things you can clear">
            {view.items.map((i) => (
              <li key={i.id} className="slot">
                <div className="slot-head"><strong>{i.title}</strong><span className="pill">{sizeWords(i.bytes)}</span></div>
                <p className="note">{i.note}</p>
                <div className="row"><Button disabled={i.bytes === 0} onClick={() => setAsk({ kind: "clear", id: i.id, title: i.title, note: i.note })}>{i.bytes === 0 ? "Nothing to clear" : "Clear"}</Button></div>
              </li>
            ))}
          </ul>
          <h3>Voice models you installed</h3>
          {installed.length === 0 ? <p className="note">No model is installed.</p> : (
            <ul className="slots" aria-label="Installed voice models">
              {installed.map((m) => (
                <li key={m.id} className="slot">
                  <div className="slot-head"><strong>{m.title}</strong><span className="pill">{sizeWords(m.bytes)}</span></div>
                  <p className="note">Removing it frees the space; you can download it again later.</p>
                  <div className="row"><Button tone="danger" onClick={() => setAsk({ kind: "model", id: m.id, title: m.title })} aria-label={`Remove ${m.title}`}>Remove</Button></div>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
      {ask && (
        <DecisionDialog title={ask.kind === "clear" ? `Clear ${ask.title.toLowerCase()}?` : `Remove ${ask.title}?`} onDismiss={() => setAsk(null)}>
          <p>{ask.kind === "clear" ? ask.note : "The model is deleted from this PC."} This cannot be undone.</p>
          <div className="row">
            <Button data-initial-focus onClick={() => setAsk(null)}>Keep it</Button>
            <Button tone="danger" onClick={() => void confirm()}>{ask.kind === "clear" ? "Clear" : "Remove"}</Button>
          </div>
        </DecisionDialog>
      )}
    </section>
  );
}
