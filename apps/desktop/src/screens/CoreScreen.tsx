import { visibleInterval } from "../core/visibleInterval";
import { useEffect, useState } from "react";
import { moodOf, type Mood } from "../core/state";
import { Avatar } from "../avatar/Avatar";
import { stateOf, type Facts } from "../avatar/machine";
import type { HostState } from "../avatar/quality";
import { useCoreProblem, type Link } from "../core/useCore";
import type { ApprovalRow, TaskRow } from "../core/types";
import { Button } from "../ui/Button";
import { DecisionDialog } from "../ui/Dialog";
import { Captions } from "../ui/Captions";
import { Live } from "../ui/Live";
import { Logo } from "../ui/Brand";
import { Icon } from "../ui/Icon";
import { ActivityPanel, AgentsPanel, GoalsPanel, noticesOf, NoticesPanel, ProjectsPanel, SystemPanel, useDashboard } from "./Hud";
import type { CoreBridge } from "../core/types";
import { riskWords, STATE_WORDS, timeLeft } from "./format";
import type { View } from "../core/state";

const MOOD_TEXT: Record<Mood, string> = {
  idle: "Ready", working: "Working", attention: "Waiting for your decision", error: "Needs attention",
};

/** The Core Interface: the avatar's place in the middle, a status line, nothing else by default. The
 *  activity tray opens on request; decisions arrive as a dialog. There is no sidebar. */
export function CoreScreen(props: {
  view: View; link: Link; now: number; facts: Facts; host: HostState | null; reducedMotion: boolean;
  captions?: string[]; bridge?: CoreBridge;
  onDecide: (id: string, grant: boolean) => void; onCancel: (id: string) => void; onWorkspace?: () => void; onControl?: () => void; onOpen?: (page: string) => void;
}) {
  const { view, link } = props;
  const dash = useDashboard(props.bridge, view.cursor);
  const mood = moodOf(view);
  const [tray, setTray] = useState(false);
  const active = view.tasks.filter((t) => t.state === "RUNNING" || t.state === "QUEUED" || t.state === "CANCEL_REQUESTED");
  const approval = view.approvals[0];
  const problem = useCoreProblem(props.bridge, link);
  const status = link === "live" ? MOOD_TEXT[mood] : link === "connecting" ? "Connecting to the core" : "Reconnecting to the core";
  const d = new Date(props.now);
  const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const date = d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
  const notices = noticesOf(view).length;
  const fine = link === "live" && mood !== "error" && mood !== "attention";
  const goto = (id: string) => () => props.onOpen ? props.onOpen(id) : props.onControl?.();
  return (
    <main className="core" data-mood={mood} aria-label="JARVIS">
      <Live text={status} />
      {problem && <p role="alert" className="problem core-problem">{problem}</p>}
      <header className="core-top">
        <span className="brand"><Logo size={30} /><span className="brand-word">JARVIS</span></span>
        <div className="core-tabs" role="group" aria-label="Main">
          <span className="core-tab" aria-current="page"><Icon name="grid" size={16} /> Overview</span>
          <button type="button" className="core-tab" aria-expanded={tray} aria-controls="activity" onClick={() => setTray(!tray)}>
            <Icon name="pulse" size={16} /> Activity{active.length > 0 ? ` (${active.length})` : ""}
          </button>
          {tray && (
          <section id="activity" className="tray" aria-label="Activity">
            <h2 className="tray-title"><Icon name="work" size={16} /> Recent work</h2>
            {view.tasks.length === 0 ? <p>Nothing has run yet.</p> : (
              <ul>
                {view.tasks.slice(0, 20).map((t) => <TaskItem key={t.id} t={t} onCancel={props.onCancel} />)}
              </ul>
            )}
          </section>
          )}
          {props.onWorkspace && <button type="button" className="core-tab" onClick={props.onWorkspace}><Icon name="chat" size={16} /> Workspace</button>}
          <button type="button" className="core-tab" onClick={goto("agents")}><Icon name="agent" size={16} /> Agents</button>
          <button type="button" className="core-tab" onClick={goto("memory")}><Icon name="memory" size={16} /> Memory</button>
          <button type="button" className="core-tab" onClick={goto("overview")}><Icon name="gear" size={16} /> Settings</button>
        </div>
        <div className="core-right">
          <span className={`pill-state ${fine ? "fine" : "warn"}`} aria-hidden="true"><span className="dot" />{fine ? "All Systems Operational" : status}</span>
          <button type="button" className="core-bell" aria-label={`${notices} notices`} onClick={() => document.getElementById("notices")?.scrollIntoView({ behavior: "smooth", block: "center" })}>
            <Icon name="bell" size={20} />{notices > 0 && <span className="hud-badge" aria-hidden="true">{notices}</span>}
          </button>
          <p className="hud-clock"><time dateTime={d.toISOString()}><strong>{time}</strong><span>{date}</span></time></p>
          {props.onControl && <button type="button" className="core-bell" aria-label="Control Center" onClick={props.onControl}><Icon name="shield" size={20} /></button>}
        </div>
      </header>
      <div className="hud">
        <div className="hud-col">
          <SystemPanel host={props.host} view={view} />
          <AgentsPanel agents={dash.agents} />
          <ActivityPanel view={view} onAll={() => setTray(true)} />
        </div>
        <div className="stage">
          <div className="orb"><span className="orb-rings" aria-hidden="true"><i /><i /><i /><i /></span><Avatar facts={props.facts} host={props.host} reducedMotion={props.reducedMotion} /></div>
          <p className="status" aria-hidden="true">{status}</p>
          <p className="stage-sub" aria-hidden="true">How can I help you today?</p>
          <Captions lines={props.captions ?? []} />
          {view.incidents.length > 0 && (
            <p className="problem" role="alert">{view.incidents.length === 1 ? "1 problem needs attention" : `${view.incidents.length} problems need attention`}</p>
          )}
          <AskBox bridge={props.bridge} onSent={props.onWorkspace} listening={view.listening} speaking={view.speaking} wake={dash.wake} />
        </div>
        <div className="hud-col">
          <GoalsPanel />
          <ProjectsPanel projects={dash.projects} />
          <NoticesPanel view={view} />
        </div>
      </div>
      {approval && <ApprovalDialog key={approval.id} a={approval} now={props.now} onDecide={props.onDecide} />}
    </main>
  );
}

const CHIPS: [string, string, string][] = [
  ["Research", "search", "Research: "], ["Code", "code", "Write code: "], ["Plan", "plan", "Make a plan for: "], ["Automate", "bolt", "Automate: "],
];

/** The prompt box under the core: a line to the first project's conversation, plus four starting points. */
function AskBox({ bridge, onSent, listening, speaking, wake }: { bridge?: CoreBridge; onSent?: () => void; listening: boolean; speaking: boolean; wake: boolean | null }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const send = async () => {
    const t = text.trim();
    if (!t || !bridge || busy) return;
    setBusy(true); setErr("");
    try {
      const projects = await bridge.listProjects();
      const id = projects[0]?.id ?? await bridge.createProject("General");
      await bridge.say(id, null, t, false);
      setText("");
      onSent?.();
    } catch (e) { setErr(e instanceof Error ? e.message : "JARVIS could not take that message."); }
    finally { setBusy(false); }
  };
  const mic = speaking ? "Speaking" : listening ? "Listening" : wake ? "Say “Jarvis”" : "Voice is off";
  return (
    <div className="ask">
      <form className="ask-box" onSubmit={(e) => { e.preventDefault(); void send(); }}>
        <label className="sr-only" htmlFor="ask-input">Ask JARVIS</label>
        <span className="ask-clip" aria-hidden="true"><Icon name="clip" size={18} /></span>
        <input id="ask-input" value={text} onChange={(e) => setText(e.target.value)} placeholder="Ask JARVIS anything…" maxLength={4000} autoComplete="off" />
        <span className={listening || speaking ? "ask-mic busy" : "ask-mic"} title={mic}><Icon name="mic" size={18} /><span className="sr-only">{mic}</span></span>
        <button type="submit" className="ask-send" aria-label="Send" disabled={!text.trim() || !bridge || busy}><Icon name="send" size={20} /></button>
      </form>
      {err && <p role="alert" className="problem">{err}</p>}
      <ul className="chips" aria-label="Starting points">
        {CHIPS.map(([name, icon, prefix]) => (
          <li key={name}><button type="button" className="chip-btn" onClick={() => { setText(prefix); document.getElementById("ask-input")?.focus(); }}><Icon name={icon} size={16} /> {name}</button></li>
        ))}
      </ul>
    </div>
  );
}

const TASK_TONE: Record<string, string> = { DONE: "ok", RUNNING: "warn", QUEUED: "warn", CANCEL_REQUESTED: "warn", CANCELLED: "idle", DEADLINE_EXCEEDED: "bad" };

function TaskItem({ t, onCancel }: { t: TaskRow; onCancel: (id: string) => void }) {
  const cancellable = t.state === "RUNNING" || t.state === "QUEUED";
  return (
    <li className="task">
      <span className="mono task-id">{t.id.slice(0, 8)}</span>
      <span className={`pill pill-${TASK_TONE[t.state] ?? "idle"}`}>{STATE_WORDS[t.state] ?? t.state}</span>
      {t.origin === "autonomous" && <span className="note">started by JARVIS</span>}
      {cancellable && <Button tone="danger" aria-label={`Cancel task ${t.id.slice(0, 8)}`} onClick={() => onCancel(t.id)}>Cancel</Button>}
    </li>
  );
}

export function ApprovalDialog({ a, now, onDecide }: { a: ApprovalRow; now: number; onDecide: (id: string, grant: boolean) => void }) {
  const [left, setLeft] = useState(now);
  useEffect(() => { const i = visibleInterval(() => setLeft(Date.now()), 1000); return () => clearInterval(i); }, []);
  const expired = a.expires_at <= left;
  return (
    <DecisionDialog title="Approve this action?" onDismiss={() => onDecide(a.id, false)} describedBy={`d-${a.id}`}>
      <dl id={`d-${a.id}`}>
        <dt>Action</dt><dd className="mono">{a.tool}</dd>
        <dt>Target</dt><dd className="mono">{a.target}</dd>
        <dt>Effect</dt><dd>{a.summary}</dd>
        <dt>Risk</dt><dd>{riskWords(a.risk)}</dd>
        <dt>Expires in</dt><dd>{expired ? "expired" : timeLeft(a.expires_at, left)}</dd>
      </dl>
      <div className="actions">
        <Button tone="plain" data-initial-focus onClick={() => onDecide(a.id, false)}>Deny</Button>
        <Button tone="primary" disabled={expired} onClick={() => onDecide(a.id, true)}>Approve</Button>
      </div>
    </DecisionDialog>
  );
}
