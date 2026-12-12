import { reasonOf } from "../core/reason";
import { hintFor } from "../core/hint";
import { useCallback, useEffect, useRef, useState } from "react";
import type { CoreBridge, ProjectSummary, ProjectTask, ProjectView, ArtifactContent } from "../core/types";
import type { View } from "../core/state";
import { Button } from "../ui/Button";
import { Live } from "../ui/Live";
import { ArtifactBody, CopyCode, OpenLink, Rendered } from "../render/Safe";
import { DecisionDialog } from "../ui/Dialog";
import { ApprovalDialog } from "./CoreScreen";
import { STATE_WORDS } from "./format";
import { Logo } from "../ui/Brand";
import { Icon } from "../ui/Icon";

const LAST = "jarvis.lastProject";
const remember = (id: string) => { try { localStorage.setItem(LAST, id); } catch { /* private mode: resume is best effort */ } };
const lastId = () => { try { return localStorage.getItem(LAST); } catch { return null; } };

/** The projects, the open project, and a way to reload it when the core reports events. */
export function useProjects(bridge: CoreBridge, cursor: number) {
  const [list, setList] = useState<ProjectSummary[]>([]);
  const [open, setOpen] = useState<ProjectView | null>(null);
  const [error, setError] = useState("");
  const [id, setId] = useState<string | null>(lastId());
  const reload = useCallback(async () => {
    try {
      const l = await bridge.listProjects();
      setList(l);
      const want = id && l.some((p) => p.id === id) ? id : l[0]?.id ?? null;
      if (want !== id) setId(want);
      setOpen(want ? await bridge.openProject(want) : null);
      setError("");
    } catch { setError("The workspace could not be loaded from the core."); }
  }, [bridge, id]);
  useEffect(() => { void reload(); }, [reload, cursor]);
  const choose = (next: string) => { remember(next); setId(next); };
  return { list, open, error, reload, choose, id };
}

function TaskRow(p: { t: ProjectTask; onPause: (id: string) => void; onResume: (id: string) => void; onCancel: (id: string) => void }) {
  const { t } = p;
  const live = ["RUNNING", "QUEUED"].includes(t.state);
  const held = ["PAUSED", "PAUSING", "PAUSE_REQUESTED", "RESUME_REQUESTED"].includes(t.state);
  const note = t.progress.at(-1)?.note;
  return (
    <li>
      <div><strong>{t.title}</strong> <span>{STATE_WORDS[t.state] ?? t.state.toLowerCase().replaceAll("_", " ")}</span></div>
      <progress max={100} value={t.percent} aria-label={`${t.title}: ${t.percent} percent`} />
      {note && <p className="note">{note}</p>}
      <div className="row">
        {t.state === "RUNNING" && <Button onClick={() => p.onPause(t.task_id)} aria-label={`Pause ${t.title}`}>Pause</Button>}
        {held && <Button onClick={() => p.onResume(t.task_id)} aria-label={`Resume ${t.title}`}>Resume</Button>}
        {(live || held) && <Button tone="danger" onClick={() => p.onCancel(t.task_id)} aria-label={`Cancel ${t.title}`}>Cancel</Button>}
      </div>
    </li>
  );
}

const hostOf = (url: string) => { try { return new URL(url).host; } catch { return url; } };

/** The Workspace surface: a project's conversation, files and activity. It is separate from the Core
 *  Interface and reachable from it; decisions still reach the owner here. */
export function Workspace(props: {
  bridge: CoreBridge; view: View; now: number; onBack: () => void;
  onDecide: (id: string, grant: boolean) => void; onCancel: (id: string) => void;
}) {
  const { bridge } = props;
  const { list, open, error, reload, choose, id } = useProjects(bridge, props.view.cursor);
  const [draft, setDraft] = useState("");
  const [waiting, setWaiting] = useState(false);
  const [pending, setPending] = useState<string | null>(null);
  const [convId, setConvId] = useState<string | null>(null);
  const [fresh, setFresh] = useState(false);
  const [query, setQuery] = useState("");
  const [copied, setCopied] = useState<string | null>(null);
  const [link, setLink] = useState<string | null>(null);
  const openConfirmed = async () => {
    const url = link;
    setLink(null);
    if (!url) return;
    try { await bridge.openLink(url); } catch (e) { setSayError(`The link was not opened. ${reasonOf(e)}`); }
  };
  useEffect(() => { setConvId(null); setFresh(false); setQuery(""); }, [id]);
  const endRef = useRef<HTMLDivElement | null>(null);
  const [sayError, setSayError] = useState("");
  const [aloud, setAloud] = useState(() => { try { return localStorage.getItem("jarvis.aloud") !== "off"; } catch { return true; } });
  const chooseAloud = (on: boolean) => { setAloud(on); try { localStorage.setItem("jarvis.aloud", on ? "on" : "off"); } catch { /* the choice lasts until the window closes */ } };
  const [name, setName] = useState("");
  const [preview, setPreview] = useState<{ meta: string; c: ArtifactContent } | null>(null);
  const convs = open?.conversations ?? [];
  const active = fresh ? undefined : convs.find((c) => c.id === convId) ?? convs.at(-1);
  const all = active?.messages ?? [];
  const needle = query.trim().toLowerCase();
  const shown = needle ? all.filter((m) => m.body.toLowerCase().includes(needle)) : all;
  const copy = async (m: { id: string; body: string }) => {
    try { await navigator.clipboard.writeText(m.body); setCopied(m.id); setTimeout(() => setCopied((c) => (c === m.id ? null : c)), 2000); }
    catch { setSayError("The answer could not be copied."); }
  };
  const act = async (f: () => Promise<unknown>) => { try { await f(); } finally { await reload(); } };
  const send = async () => {
    if (!open || !draft.trim()) return;
    const text = draft;
    setDraft("");
    setPending(text);
    setWaiting(true);
    setSayError("");
    try { await act(() => bridge.say(open.id, active?.id ?? null, text, aloud)); if (fresh) { setFresh(false); setConvId(null); } }
    catch (e) { const why = reasonOf(e); setSayError(`JARVIS could not answer. ${why}${hintFor(why) ? ` ${hintFor(why)}` : ""}`); setDraft(text); }
    finally { setWaiting(false); setPending(null); }
  };
  const count = all.length;
  // Keep the newest turn in view: after a reload, and while a sent message waits for its answer.
  useEffect(() => { endRef.current?.scrollIntoView?.({ block: "end" }); }, [count, pending]);
  const [fixes, setFixes] = useState<{ from: string; to: string }[] | null>(null);
  const correct = async () => {
    if (!draft.trim()) return;
    try {
      const r = await bridge.polish(draft);
      setDraft(r.text);
      setFixes(r.changes);
    } catch (e) { setFixes(null); setSayError(`The correction was refused. ${reasonOf(e)}`); }
  };
  const approval = props.view.approvals[0];
  return (
    <div className="ws">
    <aside className="cc-side ws-side">
      <div className="brand"><Logo size={36} /><span className="brand-word">JARVIS</span></div>
      <Button onClick={props.onBack}><Icon name="back" size={16} /> Back to JARVIS</Button>
      <section aria-label="Projects" className="ws-projects">
        <label>Project{" "}
          <select value={id ?? ""} onChange={(e) => choose(e.target.value)} disabled={list.length === 0}>
            {list.length === 0 && <option value="">No projects yet</option>}
            {list.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </label>
        <form onSubmit={(e) => { e.preventDefault(); const n = name.trim(); if (!n) return; setName(""); void act(async () => { choose(await bridge.createProject(n)); }); }}>
          <label>New project <input value={name} onChange={(e) => setName(e.target.value)} maxLength={120} /></label>
          <Button type="submit">Create</Button>
        </form>
      </section>
    </aside>
    <main className="workspace" aria-label="Workspace">
      <header className="cc-head">
        <div>
          <h1>Workspace</h1>
          <p className="note">{open ? open.name : "Create a project to start."}</p>
        </div>
      </header>
      <Live text={open ? `Project ${open.name} open` : "No project open"} />
      {(error || sayError) && <p role="alert" className="problem">{error || sayError}</p>}
      {open && (
        <>
          <CopyCode.Provider value={true}>
          <OpenLink.Provider value={setLink}>
          <section aria-label="Conversation" className="panel chat">
            <h2>{open.name}</h2>
            <div className="chat-tools">
              <label>Conversation{" "}
                <select value={active?.id ?? ""} disabled={fresh || convs.length === 0}
                  onChange={(e) => { setConvId(e.target.value); setFresh(false); }}>
                  {fresh && <option value="">New conversation</option>}
                  {convs.map((c) => <option key={c.id} value={c.id}>{c.title}</option>)}
                </select>
              </label>
              <Button onClick={() => { setFresh(true); setQuery(""); }} disabled={fresh || convs.length === 0}>New conversation</Button>
              <input type="search" aria-label="Search messages" placeholder="Search messages" value={query} onChange={(e) => setQuery(e.target.value)} />
            </div>
            {needle && <p role="status" aria-label="Search results" className="note">{shown.length} of {all.length} messages match.</p>}
            {all.length === 0 && pending === null && <p className="chat-empty">No messages yet. Ask JARVIS anything, or press the microphone on the main screen and speak.</p>}
            {shown.map((m) => (
              <article key={m.id} className={`msg msg-${m.role}`} aria-label={m.role === "user" ? "You said" : m.role === "assistant" ? "JARVIS said" : "System note"}>
                <Rendered format={m.format} body={m.body} />
                <footer className="note msg-meta">
                  {m.at > 0 && <time dateTime={new Date(m.at).toISOString()}>{new Date(m.at).toLocaleString()}</time>}
                  {m.role === "assistant" && <Button onClick={() => void copy(m)} aria-label="Copy answer">{copied === m.id ? "Copied" : "Copy"}</Button>}
                </footer>
              </article>
            ))}
            {pending !== null && (
              <article className="msg msg-user" data-pending="" aria-label="You said"><p>{pending}</p></article>
            )}
            {waiting && <p role="status" aria-label="JARVIS is working" className="msg msg-system typing">JARVIS is working<span aria-hidden="true">…</span></p>}
            <div ref={endRef} />
            <form className="composer" onSubmit={(e) => { e.preventDefault(); void send(); }}>
              <label>Message
                <textarea aria-describedby="composer-hint" value={draft} onChange={(e) => { setDraft(e.target.value); setFixes(null); }} rows={3} maxLength={60000}
                  onKeyDown={(e) => {
                    // Enter sends; Shift+Enter is a new line; a key that confirms an IME choice never sends.
                    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void send(); }
                  }} />
              </label>
              <p className="note composer-hint" id="composer-hint">Enter sends. Shift+Enter starts a new line.</p>
              <label className="check"><input type="checkbox" checked={aloud} onChange={(e) => chooseAloud(e.target.checked)} /> Read answers aloud</label>
              <Button onClick={() => void correct()} disabled={waiting || !draft.trim()}>Correct</Button>
              {fixes && (
                <p role="status" className="note">
                  {fixes.length === 0 ? "Nothing to correct." : `Corrected: ${fixes.slice(0, 8).map((c) => `${c.from} → ${c.to}`).join(", ")}`}
                </p>
              )}
              <Button type="submit" tone="primary" disabled={waiting}>{waiting ? "Waiting for the answer…" : "Send"}</Button>
            </form>
          </section>
          </OpenLink.Provider>
          </CopyCode.Provider>
          <section aria-label="Files" className="panel">
            <h2>Files</h2>
            {open.artifacts.length === 0 ? <p>No files yet.</p> : (
              <ul>
                {open.artifacts.map((a) => (
                  <li key={a.id}>{a.name} <span className="note">({a.media_type}, {a.size} bytes)</span>{" "}
                    <Button aria-label={`Preview ${a.name}`} onClick={() => void bridge.getArtifact(a.id).then((c) => setPreview({ meta: a.id, c }), () => setPreview(null))}>Preview</Button>
                  </li>
                ))}
              </ul>
            )}
            {preview && (
              <div className="preview" role="region" aria-label={`Preview of ${preview.c.name}`}>
                <ArtifactBody name={preview.c.name} media={preview.c.media_type} text={preview.c.text} b64={preview.c.b64} />
                <Button onClick={() => setPreview(null)}>Close preview</Button>
              </div>
            )}
          </section>
          <section aria-label="Activity" className="panel">
            <h2>Activity</h2>
            {open.tasks.length === 0 ? <p>No tasks in this project.</p> : (
              <ol className="timeline">
                {open.tasks.map((t) => (
                  <TaskRow key={t.task_id} t={t}
                    onPause={(i) => void act(() => bridge.pauseTask(i))}
                    onResume={(i) => void act(() => bridge.resumeTask(i))}
                    onCancel={(i) => { props.onCancel(i); void reload(); }} />
                ))}
              </ol>
            )}
          </section>
        </>
      )}
      {link && (
        <DecisionDialog title="Open this link in your browser?" onDismiss={() => setLink(null)} describedBy="link-why">
          <p id="link-why">JARVIS never opens links by itself. It will open <strong>{hostOf(link)}</strong> in your default browser, outside this window. Check the address first:</p>
          <p className="link-url"><code>{link}</code></p>
          <div className="row">
            <Button data-initial-focus="" onClick={() => setLink(null)}>Cancel</Button>
            <Button tone="primary" onClick={() => void openConfirmed()}>Open anyway</Button>
          </div>
        </DecisionDialog>
      )}
      {approval && <ApprovalDialog key={approval.id} a={approval} now={props.now} onDecide={props.onDecide} />}
    </main>
    </div>
  );
}
