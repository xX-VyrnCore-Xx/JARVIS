import type { AiStatus, Host, PolicyView } from "../core/types";
import type { View } from "../core/state";

const STATE_TEXT: Record<string, string> = {
  READY: "Ready", UNKNOWN: "Connecting", SAFE_MODE: "Safe mode", STOPPED: "Stopped",
};
const PRESSURE_TEXT: Record<string, string> = { Normal: "light", Warn: "busy", Critical: "overloaded" };

type Tone = "ok" | "warn" | "bad" | "idle";
function Card(props: { title: string; value: string; detail?: string; tone: Tone }) {
  // The tone is also written in words (never color alone).
  return (
    <li className={`card card-${props.tone}`}>
      <span className="card-title">{props.title}</span>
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

/** The dashboard at the top of the Control Center: one glance at what JARVIS is doing and what is
 *  missing. Everything is derived from what the core reported; it changes nothing. */
export function Overview(props: { view: View; policy: PolicyView; ai: AiStatus | null; memories: number; host: Host | null }) {
  const { view, policy, ai, host } = props;
  const running = view.tasks.filter((t) => t.state === "RUNNING").length;
  const waiting = view.tasks.filter((t) => t.state === "QUEUED" || t.state === "CANCEL_REQUESTED").length;
  const level = policy.ceilings.find((c) => c.layer === "global" && c.subject === "*")?.level ?? "L0";
  const used = creditUse(ai);
  const state = policy.safe_mode ? "Safe mode" : (STATE_TEXT[view.coreState] ?? view.coreState);
  return (
    <section aria-label="Overview" className="overview">
      <h2>Overview</h2>
      <ul className="cards">
        <Card title="Core" value={state} tone={policy.safe_mode ? "bad" : view.coreState === "READY" ? "ok" : "warn"}
          detail={policy.safe_mode ? "No new work is accepted" : undefined} />
        <Card title="Work" value={`${running} running, ${waiting} waiting`} tone={running + waiting > 0 ? "warn" : "idle"} />
        <Card title="Decisions" value={view.approvals.length === 0 ? "None pending" : `${view.approvals.length} waiting for you`}
          tone={view.approvals.length > 0 ? "warn" : "ok"} />
        <Card title="Problems" value={view.incidents.length === 0 ? "None" : `${view.incidents.length} open`}
          tone={view.incidents.length > 0 ? "bad" : "ok"} />
        <Card title="Autonomy" value={level} detail={policy.ceilings.length === 0 ? "Nothing set: the strictest level applies" : undefined} tone="idle" />
        <Card title="Memory" value={`${props.memories} ${props.memories === 1 ? "item" : "items"}`} tone="idle" />
        <Card title="This Mac" value={host ? `${PRESSURE_TEXT[host.pressure] ?? host.pressure} load` : "Unknown"}
          detail={host ? `Heat: ${host.thermal}` : undefined} tone={host && host.pressure !== "Normal" ? "warn" : "ok"} />
        <Card title="Cloud AI" value={!ai ? "Unknown" : ai.ready ? "Ready" : ai.configured ? "Not ready" : "Off"}
          detail={ai && !ai.ready ? (ai.blockers.length > 0 ? `${ai.blockers.length} thing${ai.blockers.length === 1 ? "" : "s"} missing, see Cloud AI below` : undefined) : ai?.model} tone={ai?.ready ? "ok" : "warn"} />
      </ul>
      {used !== null && (
        <p>
          <label>Free credits used <progress max={100} value={used} aria-valuetext={`${used} percent`} /></label>{" "}
          <span className="note">{used}% of the tightest window{used >= 90 ? ": almost used up" : ""}</span>
        </p>
      )}
    </section>
  );
}
