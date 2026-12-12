import { visibleInterval } from "../core/visibleInterval";
import { useCallback, useEffect, useState } from "react";
import type { ControlBridge, DotNote } from "../core/types";
import { Button } from "../ui/Button";

const KIND_WORDS: Record<DotNote["kind"], string> = { note: "Note", reminder: "Reminder", suggestion: "Suggestion", done: "Done" };

/** Dot's inbox (ADR-044). Notes are plain text the core wrote: they are never turned into elements and carry no
 *  action. You read them and dismiss them. */
export function Dot({ bridge }: { bridge: ControlBridge }) {
  const [notes, setNotes] = useState<DotNote[] | null>(null);
  const [problem, setProblem] = useState("");
  const load = useCallback(async () => { try { setNotes(await bridge.dot()); setProblem(""); } catch { setProblem("The core did not answer."); } }, [bridge]);
  useEffect(() => { void load(); const t = visibleInterval(() => void load(), 30_000); return () => clearInterval(t); }, [load]);
  const [name, setName] = useState("Dot");
  const [draft, setDraft] = useState("Dot");
  useEffect(() => { bridge.dotName().then((n) => { setName(n); setDraft(n); }).catch(() => {}); }, [bridge]);
  const rename = async () => { try { const n = await bridge.dotRename(draft); setName(n); setDraft(n); setProblem(""); } catch { setProblem("That name is not allowed (1 to 24 characters)."); } };
  const [auto, setAuto] = useState(false);
  useEffect(() => { bridge.dotAutonomy().then(setAuto).catch(() => {}); }, [bridge]);
  const switchAuto = async (on: boolean) => { try { setAuto(await bridge.dotSetAutonomy(on)); setProblem(""); } catch { setProblem("The core refused that."); } };
  const [asked, setAsked] = useState<string[]>([]);
  const act = async (id: string) => { try { await bridge.dotAct(id); setAsked((a) => [...a, id]); await load(); } catch { setProblem("The core refused that."); } };
  const dismiss = async (id: string) => { try { await bridge.dotDismiss(id); await load(); } catch { setProblem("The core refused that."); } };
  return (
    <section id="sec-dot" className="panel" aria-label="Dot inbox">
      <p className="note">{name} looks only at what you allow, and only reads. It leaves notes here. Nothing is changed, sent or saved until you approve it.</p>
      <div className="row">
        <label><input type="checkbox" checked={auto} onChange={(e) => void switchAuto(e.target.checked)} /> Let {name} do safe things by itself</label>
      </div>
      <p className="note">{auto ? `${name} may set reminders and remember facts on its own, up to 10 a day, and tells you each time. Calendar, mail and anything that leaves this computer still wait for your approval.` : `Off: ${name} only proposes. Switching it on allows reminders and remembered facts without asking each time; calendar and mail still need approval.`}</p>
      <div className="row">
        <label>Name <input value={draft} maxLength={24} onChange={(e) => setDraft(e.target.value)} /></label>
        <Button onClick={() => void rename()}>Save name</Button>
      </div>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {notes === null && !problem && <p className="note">Reading the inbox…</p>}
      {notes?.length === 0 && <p>Nothing is waiting for you.</p>}
      {notes && notes.length > 0 && (
        <ul className="profiles" aria-label="Notes from Dot">
          {notes.map((n) => (
            <li key={n.id}>
              <div className="slot-head"><strong>{n.title}</strong><span className="pill pill-idle">{KIND_WORDS[n.kind]}</span></div>
              {n.body && <p style={{ whiteSpace: "pre-wrap", margin: 0 }}>{n.body}</p>}
              <p className="note">{new Date(n.at).toLocaleString()}{n.sources.length > 0 ? ` · from ${n.sources.join(", ")}` : ""}</p>
              {n.proposal && <p className="note"><strong>Proposed:</strong> {n.proposal}</p>}
              {asked.includes(n.id) && <p className="note">Asked. Approve it in the approvals list; nothing happens before that.</p>}
              <div className="row">
                {n.proposal && <Button onClick={() => void act(n.id)} aria-label={`Review and approve: ${n.title}`}>Review and approve</Button>}
                <Button onClick={() => void dismiss(n.id)} aria-label={`Dismiss: ${n.title}`}>Dismiss</Button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
