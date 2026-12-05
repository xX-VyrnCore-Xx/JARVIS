import { useState } from "react";
import type { DevicesView, GithubRepo, AgentsView, CredentialSlot, CredentialsView, LearningView, WorkflowsView } from "../core/types";
import { Button } from "../ui/Button";

/** One row per slot: the state in words, a password field to replace the key, and a way to remove it.
 *  The window never holds a saved key: the field is emptied the moment it is sent. */
function SlotRow(props: { slot: CredentialSlot; keychain: boolean; onSave: (id: string, v: string) => Promise<void>; onClear: (id: string) => Promise<void> }) {
  const { slot } = props;
  const [value, setValue] = useState("");
  return (
    <li className="slot">
      <div className="slot-head">
        <strong>{slot.label}</strong>
        <span className={`pill ${slot.saved ? "pill-ok" : ""}`}>{slot.saved ? "Key saved" : "No key"}</span>
      </div>
      <p className="note">{slot.note}. {slot.used_by ? `Used for: ${slot.used_by}.` : "No connector uses this key yet: it is only kept safe."}</p>
      <form className="row" onSubmit={(e) => {
        e.preventDefault();
        const v = value.trim();
        if (!v) return;
        setValue("");
        void props.onSave(slot.id, v);
      }}>
        <label>{`${slot.saved ? "Replace" : "Enter"} key for ${slot.label}`}
          <input type="password" autoComplete="off" spellCheck={false} value={value} maxLength={400} disabled={!props.keychain} onChange={(e) => setValue(e.target.value)} />
        </label>
        <Button type="submit" disabled={!props.keychain || !value.trim()}>Save key</Button>
        {slot.saved && <Button tone="danger" onClick={() => void props.onClear(slot.id)} aria-label={`Remove the key for ${slot.label}`}>Remove</Button>}
      </form>
    </li>
  );
}

export function KeysPanel(props: { creds: CredentialsView | null; group: "ai" | "apps"; onSave: (id: string, v: string) => Promise<void>; onClear: (id: string) => Promise<void> }) {
  const { creds, group } = props;
  const slots = creds?.slots.filter((s) => s.group === group) ?? [];
  return (
    <>
      {creds && !creds.keychain && <p>Not available. <span className="note">{creds.reason}</span></p>}
      {creds?.keychain && (
        <p className="note">
          {group === "ai"
            ? "Keys are kept in the macOS Keychain. They are never shown again, never written to a file and never sent anywhere except to the service they belong to."
            : "A key saved here is kept in the macOS Keychain and nothing else. Saving a key does not connect the app: where it says no connector uses it, JARVIS cannot act on that app yet."}
        </p>
      )}
      <ul className="slots" aria-label={group === "ai" ? "AI keys" : "App keys"}>
        {slots.map((s) => <SlotRow key={s.id} slot={s} keychain={!!creds?.keychain} onSave={props.onSave} onClear={props.onClear} />)}
      </ul>
    </>
  );
}

export function WorkflowsPanel({ wf }: { wf: WorkflowsView | null }) {
  if (!wf) return null;
  if (!wf.enabled) return <p>Not connected. <span className="note">Workflows run read-only tool steps, so they need tools: set tools.roots.</span></p>;
  if (wf.runs.length === 0) return <p>No workflow has run yet.</p>;
  return (
    <ul aria-label="Workflow runs">
      {wf.runs.map((r) => (
        <li key={r.id}>
          <p><span className="mono">{r.id.slice(0, 8)}</span> <span className="pill">{r.state.toLowerCase()}</span></p>
          <ol>{r.steps.map((s) => <li key={s.name}><span className="mono">{s.name}</span> uses <span className="mono">{s.tool}</span>: {s.state.toLowerCase()}{s.attempts > 1 ? `, ${s.attempts} attempts` : ""}</li>)}</ol>
        </li>
      ))}
    </ul>
  );
}

export function AgentsPanel({ ag }: { ag: AgentsView | null }) {
  if (!ag) return null;
  return (
    <>
      <p>{ag.profiles.length} agent profiles are defined. Creating an agent is off: <span className="note">{ag.reason}.</span></p>
      <ul className="profiles" aria-label="Agent profiles">
        {ag.profiles.map((p) => (
          <li key={p.name}>
            <strong>{p.name}</strong>
            <p className="note">{p.tools.filter((t) => t.status === "implemented").length} of {p.tools.length} tools can run today</p>
            <p className="mono">{p.tools.map((t) => `${t.id}${t.status === "implemented" ? "" : " (not yet)"}`).join(", ")}</p>
          </li>
        ))}
      </ul>
    </>
  );
}

export function LearningPanel({ ln, onConsent }: { ln: LearningView | null; onConsent: (scope: string, granted: boolean) => void }) {
  if (!ln) return null;
  return (
    <>
      <p>{ln.collecting ? "JARVIS is collecting data for learning." : "Nothing is being collected."} <span className="note">{ln.collecting ? "" : ln.reason}.</span></p>
      <fieldset className="choices">
        <legend>What JARVIS may learn from</legend>
        {ln.scopes.map((s) => (
          <label key={s.scope} className="check">
            <input type="checkbox" checked={s.granted} onChange={(e) => onConsent(s.scope, e.target.checked)} /> {s.label}
          </label>
        ))}
        <p className="note">Everything is refused until you allow it, and you can take it back at any time. Allowing something only records your choice: nothing is collected yet.</p>
      </fieldset>
      <p className="note">{ln.datasets.length} datasets, {ln.strategies.length} strategies, {ln.strategies.filter((s) => s.active).length} in force. What the datasets and strategies contain is never shown here.</p>
      {ln.consents.length > 0 && (
        <table aria-label="Learning consents">
          <thead><tr><th scope="col">Scope</th><th scope="col">Permission</th></tr></thead>
          <tbody>{ln.consents.map((c) => <tr key={c.scope}><td className="mono">{c.scope}</td><td>{c.granted ? "allowed" : "not allowed"}</td></tr>)}</tbody>
        </table>
      )}
      {ln.strategies.length > 0 && (
        <table aria-label="Strategies">
          <thead><tr><th scope="col">Strategy</th><th scope="col">Version</th><th scope="col">State</th></tr></thead>
          <tbody>{ln.strategies.map((s) => <tr key={`${s.name}/${s.version}`}><td className="mono">{s.name}</td><td>{s.version}</td><td>{s.active ? "in force" : s.state}</td></tr>)}</tbody>
        </table>
      )}
    </>
  );
}

/** The one connector that works today: GitHub, read only. It runs only when the owner presses a button. */
export function GithubPanel(props: { saved: boolean; onCheck: () => Promise<{ login: string }>; onRepos: () => Promise<GithubRepo[]> }) {
  const [login, setLogin] = useState("");
  const [repos, setRepos] = useState<GithubRepo[] | null>(null);
  const [problem, setProblem] = useState("");
  if (!props.saved) return null;
  const fail = () => setProblem("GitHub could not be reached, or it did not accept the key. Wait a few seconds before trying again.");
  return (
    <section className="slot" aria-label="GitHub connection">
      <div className="slot-head"><strong>GitHub</strong><span className="pill pill-ok">Read only</span></div>
      <p className="note">JARVIS can look at whose key this is and at your recent repositories. It cannot change anything on GitHub, and only asks when you press a button.</p>
      <div className="row">
        <Button onClick={() => { setProblem(""); void props.onCheck().then((r) => setLogin(r.login), fail); }}>Check connection</Button>
        <Button onClick={() => { setProblem(""); void props.onRepos().then(setRepos, fail); }}>Show my repositories</Button>
      </div>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {login && <p>Connected as <strong className="plain">{login}</strong>.</p>}
      {repos && repos.length === 0 && <p>No repositories were found.</p>}
      {repos && repos.length > 0 && (
        <ul aria-label="Repositories">
          {repos.map((r) => <li key={r.name}><span className="plain mono">{r.name}</span> <span className="note">{r.private ? "private" : "public"} · {r.open_issues} open issues</span></li>)}
        </ul>
      )}
    </section>
  );
}

const DEVICE_WORDS: Record<string, string> = { pending: "waiting for your approval", approved: "approved", expired: "approval ended", revoked: "revoked" };

/** Paired devices as a list: nothing here pairs, approves or revokes. */
export function DevicesPanel({ dv }: { dv: DevicesView | null }) {
  if (!dv) return null;
  return (
    <>
      <p>{dv.devices.length === 0 ? "No device is paired." : `${dv.devices.length} ${dv.devices.length === 1 ? "device is" : "devices are"} known.`} Pairing a new device is off: <span className="note">{dv.reason}.</span></p>
      {dv.devices.length > 0 && (
        <table aria-label="Paired devices">
          <thead><tr><th scope="col">Device</th><th scope="col">State</th><th scope="col">May</th></tr></thead>
          <tbody>
            {dv.devices.map((d) => (
              <tr key={d.id}>
                <td><span className="plain">{d.name}</span> <span className="note mono">{d.id.slice(0, 12)}</span></td>
                <td>{DEVICE_WORDS[d.state] ?? d.state}</td>
                <td className="mono">{d.capabilities.join(", ") || "nothing"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
