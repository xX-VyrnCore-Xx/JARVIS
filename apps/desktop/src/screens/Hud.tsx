import { visibleInterval } from "../core/visibleInterval";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import type { View } from "../core/state";
import type { AgentsView, AiStatus, CoreBridge, ProjectSummary } from "../core/types";
import type { HostState } from "../avatar/quality";
type Host = HostState & { swap_used_mib?: number; cpu_percent?: number | null; ram_used_percent?: number | null; ssd_used_percent?: number | null; gpu_percent?: number | null };
import { Icon } from "../ui/Icon";
import { Spark, useHistory } from "../ui/Spark";
import { STATE_WORDS } from "./format";

/** Everything around the core on the main screen: panels that only read what the core reported (plus the
 *  owner's own goals, kept on this Mac). Nothing here changes the core. */

/** A 0-100 health figure from the three signals the core reports about this Mac. It is derived here and
 *  says so: it is not a measurement of its own. */
export function healthOf(h: Host | null): number {
  if (!h) return 0;
  let s = 100;
  s -= ({ REDUCED: 30, PAUSED: 60 } as Record<string, number>)[h.level] ?? 0;
  s -= ({ Warn: 20, Critical: 40 } as Record<string, number>)[h.pressure] ?? 0;
  s -= ({ Fair: 5, Serious: 25, Critical: 45 } as Record<string, number>)[h.thermal] ?? 0;
  return Math.max(0, Math.min(100, s));
}

function Panel({ title, icon, aside, children, label, id }: { title: string; icon: string; aside?: ReactNode; children: ReactNode; label?: string; id?: string }) {
  return (
    <section className="hud-panel" id={id} aria-label={label ?? title}>
      <h2 className="hud-title"><Icon name={icon} size={16} /><span>{title}</span>{aside !== undefined && <span className="hud-aside">{aside}</span>}</h2>
      {children}
    </section>
  );
}

function Bar({ label, pct, text, history }: { label: string; pct: number; text: string; history?: number[] }) {
  const hot = pct >= 85;
  return (
    <li className="hud-bar">
      <span className="hud-bar-label">{label}</span><span className="hud-bar-text">{history && <Spark values={history} hot={hot} />}{text}</span>
      <span className="hud-track" aria-hidden="true"><span className={hot ? "hud-fill hud-fill-hot" : "hud-fill"} style={{ width: `${Math.max(2, Math.min(100, pct))}%` }} /></span>
    </li>
  );
}

export function SystemPanel({ host, view }: { host: Host | null; view: View }) {
  const score = healthOf(host);
  const running = view.tasks.filter((t) => t.state === "RUNNING" || t.state === "QUEUED").length;
  const pressure = ({ Normal: 20, Warn: 60, Critical: 95 } as Record<string, number>)[host?.pressure ?? ""] ?? 0;
  const heat = ({ Nominal: 15, Fair: 40, Serious: 75, Critical: 95 } as Record<string, number>)[host?.thermal ?? ""] ?? 0;
  const swap = host ? Math.min(100, Math.round(((host.swap_used_mib ?? 0) / 4096) * 100)) : 0;
  const measured = [host?.cpu_percent, host?.ram_used_percent, host?.ssd_used_percent, host?.gpu_percent].some((v) => v != null);
  const C = 2 * Math.PI * 15.9;
  const hist: Record<string, number[]> = { CPU: useHistory(host?.cpu_percent), RAM: useHistory(host?.ram_used_percent), Storage: useHistory(host?.ssd_used_percent), GPU: useHistory(host?.gpu_percent) };
  return (
    <Panel title="System status" icon="mac">
      <div className="hud-system">
        <figure className="hud-gauge" aria-label={host ? `Health ${score} percent` : "Health unknown"}>
          <svg viewBox="0 0 36 36" aria-hidden="true">
            <circle className="gauge-track" cx="18" cy="18" r="15.9" />
            <circle className={score < 60 ? "gauge-fill gauge-hot" : "gauge-fill"} cx="18" cy="18" r="15.9" strokeDasharray={`${(score / 100) * C} ${C}`} />
          </svg>
          <figcaption><strong>{host ? `${score}%` : "–"}</strong><span>Health</span></figcaption>
        </figure>
        {measured ? (
          <ul className="hud-bars" aria-label="Measured load of this Mac">
            {([["CPU", host?.cpu_percent], ["RAM", host?.ram_used_percent], ["Storage", host?.ssd_used_percent], ["GPU", host?.gpu_percent]] as [string, number | null | undefined][]).map(([name, v]) => (
              <Bar key={name} label={name} pct={v ?? 0} text={v == null ? "–" : `${v}%`} history={hist[name]} />
            ))}
          </ul>
        ) : (
          <ul className="hud-bars" aria-label="Signals from this Mac">
            <Bar label="Memory" pct={pressure} text={host?.pressure ?? "–"} />
            <Bar label="Heat" pct={heat} text={host?.thermal ?? "–"} />
            <Bar label="Swap" pct={swap} text={host && host.swap_used_mib !== undefined ? `${host.swap_used_mib} MiB` : "–"} />
            <Bar label="Work" pct={running * 25} text={String(running)} />
          </ul>
        )}
      </div>
      <p className="hud-foot"><span className="hud-foot-dot" aria-hidden="true" />{running} {running === 1 ? "task" : "tasks"} active<span aria-hidden="true"> · </span>Uptime {uptime()}</p>
    </Panel>
  );
}

const STARTED = Date.now();
/** How long this window has been open, in the shortest honest words (it is the window's uptime, not the machine's). */
function uptime(): string {
  const m = Math.floor((Date.now() - STARTED) / 60_000);
  return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, "0")}m`;
}

const AGENT_ICON: Record<string, string> = { reader: "book", researcher: "spark", coder: "tool", writer: "chat", analyst: "flow" };

export function AgentsPanel({ agents }: { agents: AgentsView | null }) {
  const live = new Set((agents?.live ?? []).map((a) => a.profile));
  const profiles = agents?.profiles ?? [];
  return (
    <Panel title="Agents" icon="agent" aside={`${live.size} active`}>
      {profiles.length === 0 ? <p className="note">No helpers are defined yet.</p> : (
        <ul className="hud-agents" aria-label="Helper profiles">
          {profiles.slice(0, 8).map((p, i) => (
            <li key={p.name} className={live.has(p.name) ? "hud-agent on" : "hud-agent"}>
              <span className={`tile tone-${i % 8}`}><Icon name={AGENT_ICON[p.name] ?? "agent"} size={18} /></span>
              <span className="hud-agent-name">{p.name}</span>
              <span className="hud-agent-state">{live.has(p.name) ? "Active" : "Idle"}</span>
              <span className="hud-led" aria-hidden="true" />
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

export function ActivityPanel({ view, onAll }: { view: View; onAll?: () => void }) {
  const recent = view.tasks.slice(0, 4);
  return (
    <Panel title="Recent Activity" icon="work">
      {recent.length === 0 ? <p className="note">Nothing has run yet.</p> : (
        <ul className="hud-list">
          {recent.map((t, i) => (
            <li key={t.id} className={`hud-item hud-${t.state === "DONE" ? "ok" : t.state === "RUNNING" || t.state === "QUEUED" ? "warn" : "idle"}`}>
              <span className={`tile tone-${(i + 2) % 8}`}><Icon name={t.origin === "autonomous" ? "spark" : "work"} size={16} /></span>
              <span className="hud-text"><span className="hud-name mono">{t.id.slice(0, 8)}</span><span className="hud-when">{STATE_WORDS[t.state] ?? t.state}{t.origin === "autonomous" ? ", by JARVIS" : ""}</span></span>
              {t.state === "DONE" && <span className="hud-check" aria-hidden="true"><Icon name="check" size={14} /></span>}
            </li>
          ))}
        </ul>
      )}
      {onAll && <button type="button" className="hud-link" onClick={onAll}>View all activity <span aria-hidden="true">→</span></button>}
    </Panel>
  );
}

// ---- the owner's goals for the day: kept in this window's storage on this Mac, never sent anywhere ----

export interface Goal { id: string; text: string; done: boolean }
const GOALS_KEY = "jarvis.goals";
const today = () => new Date().toISOString().slice(0, 10);

export function loadGoals(): Goal[] {
  try {
    const raw = JSON.parse(localStorage.getItem(GOALS_KEY) ?? "null") as { day?: string; items?: Goal[] } | null;
    const items = (raw?.items ?? []).filter((g) => typeof g?.id === "string" && typeof g?.text === "string").slice(0, 12);
    // A new day keeps what was not finished and drops what was.
    return raw?.day === today() ? items : items.filter((g) => !g.done);
  } catch { return []; }
}
function saveGoals(items: Goal[]) { try { localStorage.setItem(GOALS_KEY, JSON.stringify({ day: today(), items })); } catch { /* kept until the window closes */ } }

export function GoalsPanel() {
  const [items, setItems] = useState<Goal[]>(loadGoals);
  const [draft, setDraft] = useState("");
  const change = (next: Goal[]) => { setItems(next); saveGoals(next); };
  const done = items.filter((g) => g.done).length;
  return (
    <Panel title="Today's Goals" icon="decisions" aside={`${done}/${items.length}`}>
      <ul className="hud-goals" aria-label="Goals">
        {items.map((g) => (
          <li key={g.id} className={g.done ? "hud-goal done" : "hud-goal"}>
            <label className="check"><input type="checkbox" checked={g.done} onChange={() => change(items.map((x) => x.id === g.id ? { ...x, done: !x.done } : x))} /> <span className="check-circle" aria-hidden="true"><Icon name="check" size={12} /></span> <span>{g.text}</span></label>
            <button type="button" className="hud-x" aria-label={`Remove goal ${g.text}`} onClick={() => change(items.filter((x) => x.id !== g.id))}>×</button>
          </li>
        ))}
      </ul>
      {items.length === 0 && <p className="note">No goals yet. They stay on this Mac.</p>}
      <form className="hud-add" onSubmit={(e) => { e.preventDefault(); const t = draft.trim().slice(0, 80); if (!t || items.length >= 12) return; setDraft(""); change([...items, { id: crypto.randomUUID(), text: t, done: false }]); }}>
        <label className="sr-only" htmlFor="goal-new">New goal</label>
        <input id="goal-new" value={draft} onChange={(e) => setDraft(e.target.value)} maxLength={80} placeholder="+ Add goal" />
      </form>
    </Panel>
  );
}

export function ProjectsPanel({ projects }: { projects: ProjectSummary[] | null }) {
  return (
    <Panel title="Projects" icon="book">
      {projects === null ? <p className="note">Reading…</p> : projects.length === 0 ? <p className="note">No projects yet: make one in the Workspace.</p> : (
        <ul className="hud-list">
          {projects.slice(0, 4).map((p, i) => {
            const pct = p.tasks > 0 && p.tasks_done !== undefined ? Math.round((p.tasks_done / p.tasks) * 100) : null;
            return (
              <li key={p.id} className="hud-item hud-project">
                <span className={`tile tone-${(i + 4) % 8}`}><Icon name="folder" size={18} /></span>
                <span className="hud-text"><span className="hud-name">{p.name}</span><span className="hud-when">{`${p.tasks} tasks · ${p.artifacts} files`}</span></span>
                {pct !== null && <span className="hud-pct">{pct}%</span>}
                {pct !== null && (
                  <span className="hud-track" role="progressbar" aria-label={`${p.name} progress`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct}><span className="hud-fill" style={{ width: `${pct}%` }} /></span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}

/** What wants the owner's eye, built from what the core reported: decisions, problems and how recent work ended. */
export function noticesOf(view: View): { key: string; icon: string; title: string; text: string }[] {
  const out: { key: string; icon: string; title: string; text: string }[] = [];
  for (const a of view.approvals) out.push({ key: `a${a.id}`, icon: "decisions", title: "Decision waiting", text: a.summary.slice(0, 120) });
  for (const i of view.incidents) out.push({ key: `i${i.id}`, icon: "problems", title: "Problem", text: i.kind.slice(0, 80) });
  for (const t of view.tasks.filter((x) => x.state === "DONE" || x.state === "DEADLINE_EXCEEDED").slice(0, 2)) {
    out.push({ key: `t${t.id}`, icon: "work", title: t.state === "DONE" ? "Task finished" : "Task timed out", text: t.id.slice(0, 8) });
  }
  return out.slice(0, 5);
}

export function NoticesPanel({ view }: { view: View }) {
  const [cleared, setCleared] = useState<string[]>([]);
  const list = noticesOf(view).filter((n) => !cleared.includes(n.key));
  return (
    <Panel id="notices" title="Notifications" icon="bell" aside={list.length > 0 ? <button type="button" className="hud-link hud-clear" onClick={() => setCleared(noticesOf(view).map((n) => n.key))}>Clear all</button> : undefined}>
      {list.length === 0 ? <p className="note">Nothing new.</p> : (
        <ul className="hud-notices" aria-label="Notices">
          {list.map((n, i) => (
            <li key={n.key} className="hud-notice"><span className={`tile tone-${(i * 3 + 1) % 8}`}><Icon name={n.icon} size={16} /></span><span className="readout-text"><span className="readout-label">{n.title}</span><span className="readout-value">{n.text}</span></span></li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

/** The bar across the top: the time and date, and the state of listening, notices and the link. */
/** The cloud link in one word: "ok" after a working answer, "problem" when the last attempt failed, "unknown" before any. */
export function cloudState(ai: AiStatus | null): "ok" | "problem" | "unknown" | "off" {
  if (!ai || !ai.configured) return "off";
  const l = ai.link;
  if (!l) return "unknown";
  if (l.last_error && (!l.last_ok_at || l.last_error.at >= l.last_ok_at)) return "problem";
  return l.last_ok_at ? "ok" : "unknown";
}
const CLOUD_TEXT = { ok: "Cloud AI answered", problem: "Cloud AI had a problem", unknown: "Cloud AI not tried yet", off: "Cloud AI is off" };

export function TopStatus({ now, listening, speaking, wake, notices, live, cloud = "off" }: { now: number; listening: boolean; speaking: boolean; wake: boolean | null; notices: number; live: boolean; cloud?: "ok" | "problem" | "unknown" | "off" }) {
  const d = new Date(now);
  const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const date = d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short", year: "numeric" });
  const mic = listening ? "Microphone open" : wake ? "Listening for Jarvis" : "Microphone off";
  return (
    <div className="hud-clock-row">
      <p className="hud-clock"><time dateTime={d.toISOString()}><strong>{time}</strong><span>{date}</span></time></p>
      <ul className="hud-icons" aria-label="Status icons">
        <li title={mic} className={listening || wake ? "on" : ""}><Icon name="mic" size={22} /><span className="sr-only">{mic}</span></li>
        <li title={speaking ? "Speaking" : "Quiet"} className={speaking ? "on" : ""}><Icon name="spark" size={22} /><span className="sr-only">{speaking ? "Speaking" : "Quiet"}</span></li>
        <li title={`${notices} notices`} className={notices ? "on" : ""}><Icon name="problems" size={22} />{notices > 0 && <span className="hud-badge" aria-hidden="true">{notices}</span>}<span className="sr-only">{notices} notices</span></li>
        <li title={CLOUD_TEXT[cloud]} className={cloud === "ok" ? "on" : cloud === "problem" ? "off" : ""}><Icon name="cloud" size={22} /><span className="sr-only">{CLOUD_TEXT[cloud]}</span></li>
        <li title={live ? "Connected" : "Not connected"} className={live ? "on" : "off"}><Icon name="plug" size={22} /><span className="sr-only">{live ? "Connected to the core" : "Not connected to the core"}</span></li>
      </ul>
    </div>
  );
}

/** The strip under the core: what the ears are doing, with a waveform that moves while it hears or speaks. */
export function MicDock({ listening, speaking, wake }: { listening: boolean; speaking: boolean; wake: boolean | null }) {
  const text = speaking ? "Speaking" : listening ? "Listening" : wake ? "Say “Jarvis”" : "Voice is off";
  const busy = listening || speaking;
  return (
    <div className={busy ? "hud-dock busy" : "hud-dock"}>
      <span className="hud-wave" aria-hidden="true">{Array.from({ length: 9 }, (_, i) => <i key={i} style={{ animationDelay: `${i * 90}ms` }} />)}</span>
      <span className="hud-mic"><Icon name="mic" size={26} /></span>
      <span className="hud-dock-text" aria-hidden="true">{text}</span>
      <span className="hud-wave" aria-hidden="true">{Array.from({ length: 9 }, (_, i) => <i key={i} style={{ animationDelay: `${(8 - i) * 90}ms` }} />)}</span>
    </div>
  );
}

/** The slow data the panels need, read every ten seconds and when the log moves. */
export function useDashboard(bridge: CoreBridge | undefined, cursor: number) {
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [agents, setAgents] = useState<AgentsView | null>(null);
  const [wake, setWake] = useState<boolean | null>(null);
  const [ai, setAi] = useState<AiStatus | null>(null);
  const read = useCallback(async () => {
    if (!bridge) return;
    await Promise.allSettled([
      bridge.listProjects().then(setProjects),
      bridge.agents().then(setAgents),
      bridge.voice().then((v) => setWake(v.wake)),
      bridge.ai().then(setAi),
    ]);
  }, [bridge]);
  useEffect(() => { void read(); }, [read, cursor]);
  useEffect(() => { const i = visibleInterval(() => void read(), 10_000); return () => clearInterval(i); }, [read]);
  return { projects, agents, wake, ai };
}
