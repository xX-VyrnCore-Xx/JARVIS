import { useEffect, useState } from "react";
import { moodOf, type Mood } from "../core/state";
import { Avatar } from "../avatar/Avatar";
import { stateOf, type Facts } from "../avatar/machine";
import type { HostState } from "../avatar/quality";
import type { Link } from "../core/useCore";
import type { ApprovalRow, TaskRow } from "../core/types";
import { Button } from "../ui/Button";
import { DecisionDialog } from "../ui/Dialog";
import { Captions } from "../ui/Captions";
import { Live } from "../ui/Live";
import { Logo } from "../ui/Brand";
import { Icon } from "../ui/Icon";
import { riskWords, STATE_WORDS, timeLeft } from "./format";
import type { View } from "../core/state";

const MOOD_TEXT: Record<Mood, string> = {
  idle: "Ready", working: "Working", attention: "Waiting for your decision", error: "Needs attention",
};

/** The Core Interface: the avatar's place in the middle, a status line, nothing else by default. The
 *  activity tray opens on request; decisions arrive as a dialog. There is no sidebar. */
export function CoreScreen(props: {
  view: View; link: Link; now: number; facts: Facts; host: HostState | null; reducedMotion: boolean;
  captions?: string[];
  onDecide: (id: string, grant: boolean) => void; onCancel: (id: string) => void; onWorkspace?: () => void; onControl?: () => void;
}) {
  const { view, link } = props;
  const mood = moodOf(view);
  const [tray, setTray] = useState(false);
  const active = view.tasks.filter((t) => t.state === "RUNNING" || t.state === "QUEUED" || t.state === "CANCEL_REQUESTED");
  const approval = view.approvals[0];
  const status = link === "live" ? MOOD_TEXT[mood] : link === "connecting" ? "Connecting to the core" : "Reconnecting to the core";
  return (
    <main className="core" aria-label="JARVIS">
      <Live text={status} />
      <header className="core-top">
        <span className="brand"><Logo size={30} /><span className="brand-word">JARVIS</span></span>
        <span className={`chip chip-${mood}`} aria-hidden="true"><span className="dot" />{status}</span>
      </header>
      <div className={tray ? "hud hud-open" : "hud"}>
        <section className="rail" aria-label="System readouts">
          <h2 className="rail-title">Systems</h2>
          <ul className="readouts">
            <Readout icon="core" label="Core" value={link === "live" ? MOOD_TEXT[mood] : "Not connected"} tone={link === "live" ? "ok" : "warn"} />
            <Readout icon="work" label="Work" value={active.length === 0 ? "Nothing running" : `${active.length} running or waiting`} tone={active.length ? "warn" : "idle"} />
            <Readout icon="decisions" label="Decisions" value={view.approvals.length === 0 ? "None pending" : `${view.approvals.length} waiting`} tone={view.approvals.length ? "warn" : "ok"} />
            <Readout icon="problems" label="Problems" value={view.incidents.length === 0 ? "None" : String(view.incidents.length)} tone={view.incidents.length ? "bad" : "ok"} />
            <Readout icon="mac" label="This Mac" value={props.host ? hostWords(props.host) : "Reading…"} tone={props.host && props.host.level !== "NORMAL" ? "warn" : "ok"} />
          </ul>
        </section>
        <div className="stage">
          <Avatar facts={props.facts} host={props.host} reducedMotion={props.reducedMotion} />
          <p className="status" aria-hidden="true">{status}</p>
          <Captions lines={props.captions ?? []} />
          {view.incidents.length > 0 && (
            <p className="problem" role="alert">{view.incidents.length === 1 ? "1 problem needs attention" : `${view.incidents.length} problems need attention`}</p>
          )}
        </div>
        <section className="rail rail-right" aria-label="Assistant readouts">
          <h2 className="rail-title">Assistant</h2>
          <ul className="readouts">
            <Readout icon="spark" label="Hearing" value={view.listening ? "Microphone open" : "Not listening"} tone={view.listening ? "warn" : "idle"} />
            <Readout icon="chat" label="Thinking" value={view.thinking ? "Working out an answer" : "Idle"} tone={view.thinking ? "warn" : "idle"} />
            <Readout icon="book" label="Speaking" value={view.speaking ? "Talking now" : "Quiet"} tone={view.speaking ? "warn" : "idle"} />
          </ul>
        </section>
      </div>
      <div className="bar">
        <Button aria-expanded={tray} aria-controls="activity" onClick={() => setTray(!tray)}>
          <Icon name="work" size={16} /> Activity{active.length > 0 ? ` (${active.length})` : ""}
        </Button>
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

        {props.onWorkspace && <Button onClick={props.onWorkspace}><Icon name="chat" size={16} /> Workspace</Button>}
        {props.onControl && <Button onClick={props.onControl}><Icon name="shield" size={16} /> Control Center</Button>}
      </div>
      {approval && <ApprovalDialog key={approval.id} a={approval} now={props.now} onDecide={props.onDecide} />}
    </main>
  );
}

/** One line of the left rail: what it is, what it says, and a tone that is also written in the words. */
function Readout({ icon, label, value, tone }: { icon: string; label: string; value: string; tone: "ok" | "warn" | "bad" | "idle" }) {
  return (
    <li className={`readout readout-${tone}`}>
      <span className="readout-icon"><Icon name={icon} size={18} /></span>
      <span className="readout-text"><span className="readout-label">{label}</span><span className="readout-value">{value}</span></span>
    </li>
  );
}

function hostWords(h: HostState): string {
  if (h.level === "PAUSED") return "Paused to protect the Mac";
  if (h.level === "REDUCED" || h.pressure !== "Normal" || h.thermal === "Serious" || h.thermal === "Critical") return "Under load, JARVIS eases off";
  return "Running well";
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
  useEffect(() => { const i = setInterval(() => setLeft(Date.now()), 1000); return () => clearInterval(i); }, []);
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
