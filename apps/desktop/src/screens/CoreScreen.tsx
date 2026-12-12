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
import { ActivityPanel, AgentsPanel, cloudState, GoalsPanel, MicDock, noticesOf, NoticesPanel, ProjectsPanel, SystemPanel, TopStatus, useDashboard } from "./Hud";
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
  onDecide: (id: string, grant: boolean) => void; onCancel: (id: string) => void; onWorkspace?: () => void; onControl?: () => void;
}) {
  const { view, link } = props;
  const dash = useDashboard(props.bridge, view.cursor);
  const mood = moodOf(view);
  const [tray, setTray] = useState(false);
  const active = view.tasks.filter((t) => t.state === "RUNNING" || t.state === "QUEUED" || t.state === "CANCEL_REQUESTED");
  const approval = view.approvals[0];
  const problem = useCoreProblem(props.bridge, link);
  const status = link === "live" ? MOOD_TEXT[mood] : link === "connecting" ? "Connecting to the core" : "Reconnecting to the core";
  return (
    <main className="core" data-mood={mood} aria-label="JARVIS">
      <Live text={status} />
      {problem && <p role="alert" className="problem core-problem">{problem}</p>}
      <header className="core-top">
        <TopStatus now={props.now} listening={view.listening} speaking={view.speaking} wake={dash.wake} notices={noticesOf(view).length} live={link === "live"} cloud={cloudState(dash.ai)} />
        <span className="brand"><Logo size={30} /><span className="brand-word">JARVIS</span></span>
        <span className={`chip chip-${mood}`} aria-hidden="true"><span className="dot" />{status}</span>
      </header>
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
      <div className="hud">
        <div className="hud-col">
          <SystemPanel host={props.host} view={view} />
          <AgentsPanel agents={dash.agents} />
          <ActivityPanel view={view} />
        </div>
        <div className="stage">
          <Avatar facts={props.facts} host={props.host} reducedMotion={props.reducedMotion} />
          <p className="status" aria-hidden="true">{status}</p>
          <Captions lines={props.captions ?? []} />
          {view.incidents.length > 0 && (
            <p className="problem" role="alert">{view.incidents.length === 1 ? "1 problem needs attention" : `${view.incidents.length} problems need attention`}</p>
          )}
          <MicDock listening={view.listening} speaking={view.speaking} wake={dash.wake} />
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
