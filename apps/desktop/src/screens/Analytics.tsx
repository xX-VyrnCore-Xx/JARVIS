import { useCallback, useEffect, useState } from "react";
import type { AiAnalytics, AnalyticsPeriod, ControlBridge } from "../core/types";
import { Button } from "../ui/Button";

/** USD from micro-dollars: cents above $1, four decimals below so a small use never shows as free. */
export function usd(micros: number): string {
  const v = micros / 1_000_000;
  if (micros === 0) return "$0.00";
  return v >= 1 ? `$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}` : `$${v.toFixed(4)}`;
}
const n = (v: number) => v.toLocaleString("en-US");

function Period({ title, p }: { title: string; p: AnalyticsPeriod }) {
  return (
    <tr>
      <th scope="row">{title}</th>
      <td>{n(p.requests)}</td><td>{n(p.input_tokens)}</td><td>{n(p.output_tokens)}</td>
      <td>{usd(p.mixed_cost_micros)}</td>
    </tr>
  );
}

/** What the AI used and what the same use would cost on Claude models. The figures are list-price estimates. */
export function Analytics({ bridge }: { bridge: ControlBridge }) {
  const [a, setA] = useState<AiAnalytics | null>(null);
  const [problem, setProblem] = useState("");
  const [draft, setDraft] = useState("");
  const load = useCallback(async () => { try { const v = await bridge.analytics(); setA(v); setDraft(v.budget_micros ? String(v.budget_micros / 1_000_000) : ""); setProblem(""); } catch { setProblem("The core did not answer."); } }, [bridge]);
  useEffect(() => { void load(); }, [load]);
  const save = async () => {
    const v = draft.trim() === "" ? 0 : Number(draft);
    if (!Number.isFinite(v) || v < 0) { setProblem("The budget is an amount in USD, 0 or more."); return; }
    try { await bridge.setAnalyticsBudget(v); await load(); } catch { setProblem("The core refused that budget."); }
  };
  return (
    <section id="sec-analytics" className="panel" aria-label="AI analytics">
      <p className="note">Tokens JARVIS sent to and received from the cloud models, and what the same tokens would cost at Claude's list prices. Nothing here is charged: the cloud path runs on free credits.</p>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {!a && !problem && <p className="note">Reading the figures…</p>}
      {a && (
        <>
          <h2>Use</h2>
          <table aria-label="Use by period">
            <thead><tr><th scope="col">Period</th><th scope="col">Requests</th><th scope="col">Tokens in</th><th scope="col">Tokens out</th><th scope="col">Cost on Claude, same routing</th></tr></thead>
            <tbody><Period title="Today" p={a.today} /><Period title="This month" p={a.month} /><Period title="All time" p={a.all} /></tbody>
          </table>
          <p className="note">“Same routing” prices quick requests as Claude Haiku 5.5, general ones as Claude Sonnet 5.5 and hard ones as Claude Opus 5.5.</p>

          <h2>This month at each Claude model</h2>
          <table aria-label="This month at each Claude model">
            <thead><tr><th scope="col">Model</th><th scope="col">Input per 1M</th><th scope="col">Output per 1M</th><th scope="col">Cost this month</th></tr></thead>
            <tbody>
              {a.month.claude.map((c) => {
                const pr = a.prices.find((p) => p.id === c.id);
                return <tr key={c.id}><th scope="row">{c.name}</th><td>{pr ? usd(pr.input_micros_per_mtok) : ""}</td><td>{pr ? usd(pr.output_micros_per_mtok) : ""}</td><td>{usd(c.cost_micros)}</td></tr>;
              })}
            </tbody>
          </table>

          <h2>Projection for 30 days</h2>
          <p>
            At the pace of the last {a.projection.basis_days} {a.projection.basis_days === 1 ? "day" : "days"}: {n(a.projection.month_input_tokens)} tokens in and {n(a.projection.month_output_tokens)} out, about <strong>{usd(a.projection.month_micros_mixed)}</strong> with the same routing.
          </p>
          <table aria-label="Projection at each Claude model">
            <thead><tr><th scope="col">Model</th><th scope="col">Projected cost</th><th scope="col">Of your budget</th></tr></thead>
            <tbody>
              {a.projection.claude.map((c) => <tr key={c.id}><th scope="row">{c.name}</th><td>{usd(c.cost_micros)}</td><td>{c.budget_pct === null ? "no budget set" : `${c.budget_pct} %`}</td></tr>)}
            </tbody>
          </table>
          <div className="row">
            <label>Monthly budget in USD <input inputMode="decimal" value={draft} onChange={(e) => setDraft(e.target.value)} /></label>
            <Button onClick={() => void save()}>Save budget</Button>
          </div>
          <p className="note">The budget only frames these figures; it does not limit anything.</p>

          <h2>By model and by agent (this month)</h2>
          {a.month.by_model.length === 0 ? <p>No cloud requests yet this month.</p> : (
            <>
              <table aria-label="Use by model">
                <thead><tr><th scope="col">Model</th><th scope="col">Kind</th><th scope="col">Requests</th><th scope="col">Tokens in</th><th scope="col">Tokens out</th></tr></thead>
                <tbody>{a.month.by_model.map((m) => <tr key={`${m.provider}/${m.model}`}><th scope="row">{m.model}</th><td>{m.tier}</td><td>{n(m.requests)}</td><td>{n(m.input_tokens)}</td><td>{n(m.output_tokens)}</td></tr>)}</tbody>
              </table>
              <table aria-label="Use by agent">
                <thead><tr><th scope="col">Agent</th><th scope="col">Requests</th><th scope="col">Tokens in</th><th scope="col">Tokens out</th></tr></thead>
                <tbody>{a.month.by_agent.map((g) => <tr key={g.agent}><th scope="row">{g.agent}</th><td>{n(g.requests)}</td><td>{n(g.input_tokens)}</td><td>{n(g.output_tokens)}</td></tr>)}</tbody>
              </table>
            </>
          )}
          <p className="note">{a.note} Prices checked {a.prices_as_of}; check Anthropic's pricing page before relying on them.</p>
        </>
      )}
    </section>
  );
}
