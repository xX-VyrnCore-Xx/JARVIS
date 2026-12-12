import type { AiStatus, CredentialsView, GoogleView, Host, PolicyView } from "../core/types";
import { hintFor } from "../core/hint";
import type { View } from "../core/state";
import { Icon } from "../ui/Icon";

const STATE_TEXT: Record<string, string> = {
  READY: "Ready", UNKNOWN: "Connecting", SAFE_MODE: "Safe mode", STOPPED: "Stopped",
};
const PRESSURE_TEXT: Record<string, string> = { Normal: "light", Warn: "busy", Critical: "overloaded" };

type Tone = "ok" | "warn" | "bad" | "idle";
const TONE_WORD: Record<Tone, string> = { ok: "OK", warn: "Check", bad: "Problem", idle: "" };

function HostTelemetry({ host }: { host: Host | null }) {
  const readings = [
    { label: "CPU", value: host?.cpu_percent },
    { label: "RAM", value: host?.ram_used_percent },
    { label: "Storage", value: host?.ssd_used_percent },
    { label: "GPU", value: host?.gpu_percent },
  ];
  return (
    <section className="overview-console" aria-label="System telemetry">
      <h3><Icon name="mac" size={18} />System telemetry</h3>
      <dl className="overview-readings">
        {readings.map(({ label, value }) => {
          const percent = value == null || !Number.isFinite(value) ? null : Math.round(Math.max(0, Math.min(100, value)));
          return (
            <div className="overview-reading" key={label}>
              <dt>{label}</dt>
              <dd>{percent === null ? "Unavailable" : `${percent}%`}</dd>
              <dd className="overview-track" aria-hidden="true"><span style={{ width: `${percent ?? 0}%` }} /></dd>
            </div>
          );
        })}
      </dl>
    </section>
  );
}

function Workload({ running, queued, stopping }: { running: number; queued: number; stopping: number }) {
  const stages = [
    { label: "Running", count: running, tone: "running" },
    { label: "Queued", count: queued, tone: "queued" },
    { label: "Stopping", count: stopping, tone: "stopping" },
  ];
  const total = running + queued + stopping;
  return (
    <section className="overview-console" aria-label="Task pipeline">
      <h3><Icon name="work" size={18} />Task pipeline</h3>
      <div className="overview-track overview-pipeline" aria-hidden="true">
        {stages.map(({ tone, count }) => (
          <span key={tone} className={`overview-${tone}`} style={{ width: `${total ? (100 * count) / total : 0}%` }} />
        ))}
      </div>
      <dl className="overview-stages">
        {stages.map(({ label, count, tone }) => (
          <div className={`overview-${tone}`} key={tone}><dt>{label}</dt><dd>{count}</dd></div>
        ))}
      </dl>
      <a href="#sec-work">Open running work</a>
    </section>
  );
}

function Card(props: { title: string; value: string; detail?: string; tone: Tone; icon: string }) {
  // The tone is also written in words (never color alone).
  return (
    <li className={`card card-${props.tone}`}>
      <span className="card-head">
        <span className="card-icon"><Icon name={props.icon} /></span>
        <span className="card-title">{props.title}</span>
        {TONE_WORD[props.tone] && <span className={`pill pill-${props.tone}`}>{TONE_WORD[props.tone]}</span>}
      </span>
      <strong className="card-value">{props.value}</strong>
      {props.detail && <span className="note">{props.detail}</span>}
    </li>
  );
}

/** Share of the tightest free-credit window already used, 0 to 100, or null when there is no quota. */
export function creditUse(ai: AiStatus | null): number | null {
  if (!ai || ai.credits.length === 0) return null;
  const shares = ai.credits.flatMap((c) => [
    c.max_requests > 0 ? c.requests / c.max_requests : 1,
    c.max_tokens > 0 ? c.tokens / c.max_tokens : 1,
  ]);
  return Math.min(100, Math.round(Math.max(...shares) * 100));
}

const TIER_WORDS = { fast: "Short chat", general: "General", strong: "Long and analytical" } as const;

/** Which models answer, and for what; the orchestrator picks one per request (ADR-033). Read only. */
function Models({ ai }: { ai: AiStatus | null }) {
  const list = ai?.models ?? [];
  if (!ai || list.length === 0) return null;
  const link = ai.link;
  return (
    <section className="overview-console" role="region" aria-label="Models">
      <h3><Icon name="spark" size={18} />Models</h3>
      <ul className="connectors">
        {list.map((m) => (
          <li key={m.id} className="conn">
            <span><span className="note">{TIER_WORDS[m.tier] ?? m.tier}</span> <span className="mono">{m.model}</span></span>
          </li>
        ))}
      </ul>
      {link && (link.ok > 0 || link.failed > 0) && (
        <p className="note">{link.ok} answered, {link.failed} failed{link.last_latency_ms != null ? `; last one took ${(link.last_latency_ms / 1000).toFixed(1)} s` : ""}.</p>
      )}
      <a href="#sec-cloud">Manage Cloud AI</a>
    </section>
  );
}

function Connectors({ ai, google, creds }: { ai: AiStatus | null; google: GoogleView | null; creds: CredentialsView | null }) {
  const github = creds?.slots.find((x) => x.id === "connector:github");
  const rows: { key: string; name: string; state: string; tone: Tone; href: string }[] = [
    { key: "ai", name: "Cloud AI", state: !ai ? "Unknown" : ai.ready ? "Ready" : ai.configured ? "Not ready" : "Off", tone: ai?.ready ? "ok" : ai?.configured ? "warn" : "idle", href: "#sec-cloud" },
    ...(google?.services ?? []).map((x) => ({ key: x.service, name: { gmail: "Gmail", calendar: "Calendar", calendar_write: "Calendar (add events)", mail_compose: "Gmail (drafts)" }[x.service], state: x.connected ? "Connected" : "Not connected", tone: (x.connected ? "ok" : "idle") as Tone, href: "#sec-apps" })),
    { key: "github", name: "GitHub", state: !creds ? "Unknown" : github?.saved ? "Key saved" : "No key", tone: (github?.saved ? "ok" : "idle") as Tone, href: "#sec-apps" },
  ];
  const problem = ai?.link?.last_error?.reason;
  const hint = problem ? hintFor(problem) : null;
  return (
    <section className="overview-console" role="region" aria-label="Connectors">
      <h3><Icon name="cloud" size={18} />Connectors</h3>
      <ul className="connectors">
        {rows.map((r) => (
          <li key={r.key} className={`conn conn-${r.tone}`}>
            <a href={r.href} aria-label={`${r.name}: ${r.state}`}>{r.name}</a>
            <span className={r.tone === "idle" ? "note" : `pill pill-${r.tone}`}>{r.state}</span>
          </li>
        ))}
      </ul>
      {problem && <p className="note">Last cloud problem: {problem}{hint ? ` ${hint}` : ""}</p>}
    </section>
  );
}


/** The middle of the dashboard: the core as a calm orb, one word for how it is, and the way to ask. */
function Hero({ state, tone, onAsk }: { state: string; tone: Tone; onAsk?: () => void }) {
  const links: [string, string, string][] = [["Running work", "#sec-work", "work"], ["Files", "#sec-files", "folder"], ["Memory", "#sec-memory", "memory"], ["Agents", "#sec-agents", "agent"]];
  return (
    <section className="hero" aria-label="JARVIS">
      <div className={`orb orb-${tone}`} aria-hidden="true"><span className="orb-ring" /><span className="orb-ring orb-ring-2" /></div>
      <p className="hero-state">{state === "Ready" ? "Ready" : `Core: ${state.toLowerCase()}`}</p>
      <p className="note">How can I help you today?</p>
      {onAsk && <button type="button" className="hero-ask" onClick={onAsk}>Ask JARVIS anything…</button>}
      <ul className="hero-links" aria-label="Go to">
        {links.map(([label, href, icon]) => <li key={href}><a href={href}><Icon name={icon} size={16} />{label}</a></li>)}
      </ul>
    </section>
  );
}

/** The dashboard at the top of the Control Center: one glance at what JARVIS is doing and what is
 *  missing. Everything is derived from what the core reported; it changes nothing. */
export function Overview(props: { onAsk?: () => void; view: View; policy: PolicyView; ai: AiStatus | null; memories: number; host: Host | null; google?: GoogleView | null; creds?: CredentialsView | null }) {
  const { view, policy, ai, host } = props;
  const running = view.tasks.filter((t) => t.state === "RUNNING").length;
  const queued = view.tasks.filter((t) => t.state === "QUEUED").length;
  const stopping = view.tasks.filter((t) => t.state === "CANCEL_REQUESTED").length;
  const waiting = queued + stopping;
  const level = policy.ceilings.find((c) => c.layer === "global" && c.subject === "*")?.level ?? "L0";
  const used = creditUse(ai);
  const state = policy.safe_mode ? "Safe mode" : (STATE_TEXT[view.coreState] ?? view.coreState);
  // What needs the owner, in words, each with the place that fixes it. Derived only; changes nothing.
  const attention: { key: string; text: string; href?: string }[] = [];
  if (view.approvals.length > 0) attention.push({ key: "decisions", text: `${view.approvals.length} ${view.approvals.length === 1 ? "decision is" : "decisions are"} waiting for you (answer in the main window)` });
  if (view.incidents.length > 0) attention.push({ key: "problems", text: `${view.incidents.length} ${view.incidents.length === 1 ? "problem is" : "problems are"} open` });
  if (ai && ai.configured && !ai.ready) attention.push({ key: "cloud", text: "Cloud AI is not ready", href: "#sec-cloud" });
  if (policy.ceilings.length === 0) attention.push({ key: "autonomy", text: "No autonomy limit is set: the strictest level applies", href: "#sec-autonomy" });
  return (
    <section aria-label="Overview" className="overview">
      <h2 className="sr-only">Overview</h2>
      {attention.length > 0 ? (
        <ul className="attention" aria-label="Needs your attention">
          {attention.map((a) => (
            <li key={a.key}>{a.href ? <a href={a.href}>{a.text}</a> : <span>{a.text}</span>}</li>
          ))}
        </ul>
      ) : (
        <p className="attention-clear note">Nothing needs your attention.</p>
      )}
      <div className="overview-grid">
        <div className="overview-col">
          <Workload running={running} queued={queued} stopping={stopping} />
          <HostTelemetry host={host} />
        </div>
        <Hero state={state} tone={policy.safe_mode ? "bad" : view.coreState === "READY" ? "ok" : "warn"} onAsk={props.onAsk} />
        <div className="overview-col">
          <Connectors ai={ai} google={props.google ?? null} creds={props.creds ?? null} />
          <Models ai={ai} />
        </div>
      </div>
      <ul className="cards">
        <Card icon="core" title="Core" value={state} tone={policy.safe_mode ? "bad" : view.coreState === "READY" ? "ok" : "warn"}
          detail={policy.safe_mode ? "No new work is accepted" : undefined} />
        <Card icon="work" title="Work" value={`${running} running, ${waiting} waiting`} tone={running + waiting > 0 ? "warn" : "idle"} />
        <Card icon="decisions" title="Decisions" value={view.approvals.length === 0 ? "None pending" : `${view.approvals.length} waiting for you`}
          tone={view.approvals.length > 0 ? "warn" : "ok"} />
        <Card icon="problems" title="Problems" value={view.incidents.length === 0 ? "None" : `${view.incidents.length} open`}
          tone={view.incidents.length > 0 ? "bad" : "ok"} />
        <Card icon="autonomy" title="Autonomy" value={level} detail={policy.ceilings.length === 0 ? "Nothing set: the strictest level applies" : undefined} tone="idle" />
        <Card icon="memory" title="Memory" value={`${props.memories} ${props.memories === 1 ? "item" : "items"}`} tone="idle" />
        <Card icon="mac" title="Host" value={host ? `${PRESSURE_TEXT[host.pressure] ?? host.pressure} load` : "Unknown"}
          detail={host ? `Heat: ${host.thermal}` : undefined} tone={!host ? "idle" : host.pressure !== "Normal" ? "warn" : "ok"} />
        <Card icon="cloud" title="Cloud AI" value={!ai ? "Unknown" : ai.ready ? "Ready" : ai.configured ? "Not ready" : "Off"}
          detail={ai && !ai.ready ? (ai.blockers.length > 0 ? `${ai.blockers.length} thing${ai.blockers.length === 1 ? "" : "s"} missing, see Cloud AI below` : undefined) : ai?.model} tone={ai?.ready ? "ok" : "warn"} />
      </ul>
      {used !== null && (
        <div className="credits">
          <svg className="gauge" viewBox="0 0 36 36" aria-hidden="true" focusable="false">
            <circle cx="18" cy="18" r="15.9" className="gauge-track" />
            <circle cx="18" cy="18" r="15.9" className={`gauge-fill${used >= 90 ? " gauge-hot" : ""}`} strokeDasharray={`${used} 100`} pathLength={100} />
            <text x="18" y="21" textAnchor="middle" className="gauge-text" fontSize={8}>{used}%</text>
          </svg>
          <p>
            <label>Usage used <progress max={100} value={used} aria-valuetext={`${used} percent`} /></label>{" "}
            <span className="note">{used}% of the tightest window{used >= 90 ? ": almost used up" : ""}</span>
          </p>
        </div>
      )}
    </section>
  );
}
