import { visibleInterval } from "../core/visibleInterval";
import { useEffect, useRef, useState } from "react";
import type { CalendarItem, DevicesView, GoogleView, MailItem, GithubRepo, AgentsView, CredentialSlot, CredentialsView, LearningView, WorkflowsView } from "../core/types";
import { Button } from "../ui/Button";


/** Where to get each key, in plain steps. Shown beside "Save key". */
const KEY_GUIDE: Record<string, string[]> = {
  "provider:nvidia-nim": ["Open build.nvidia.com and sign in.", "Open any model page and choose “Get API Key”.", "Copy the key that starts with nvapi-, paste it here and press Save key."],
  "connector:github": ["On GitHub open Settings, Developer settings, Personal access tokens.", "Create a fine-grained token with read access only to the repositories you want.", "Copy it, paste it here and press Save key."],
  "connector:google-client-id": ["In Google Cloud Console create a project, then APIs and services, Credentials.", "Create an OAuth client of type Desktop app.", "Paste its client id here, or load the whole client_secret file in the Google box below."],
  "connector:google-client-secret": ["Use the same OAuth client of type Desktop app.", "Paste its client secret here, or load the whole client_secret file in the Google box below."],
};
const GENERIC_GUIDE = ["Open the service's website and sign in.", "Find its API or developer settings and create a key with the least access you need.", "Copy it, paste it here and press Save key. It is stored safely and never shown again."];

function KeyGuide({ id }: { id: string }) {
  const steps = KEY_GUIDE[id] ?? GENERIC_GUIDE;
  return (
    <details className="key-guide">
      <summary>How to get this key</summary>
      <ol>{steps.map((t) => <li key={t}>{t}</li>)}</ol>
    </details>
  );
}

/** Reads the file Google gives for a desktop OAuth client ("client_secret_….json"). Returns null if it is not one. */
export function parseGoogleClient(text: string): { id: string; secret: string } | null {
  try {
    const j = JSON.parse(text) as Record<string, { client_id?: unknown; client_secret?: unknown } | undefined>;
    const c = j.installed ?? j.web;
    if (c && typeof c.client_id === "string" && typeof c.client_secret === "string" && c.client_id && c.client_secret) return { id: c.client_id.trim(), secret: c.client_secret.trim() };
  } catch { /* not JSON */ }
  return null;
}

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
      <KeyGuide id={slot.id} />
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

export function ReconcilePanel({ items, onResolve }: { items: { id: string; task_id: string; reason: string }[]; onResolve: (id: string, how: "retry" | "happened" | "fail") => void }) {
  if (items.length === 0) return null;
  return (
    <div role="region" aria-label="Waiting for your decision">
      <h3>Waiting for your decision</h3>
      <p className="note">These tasks were cut off while doing something that may already have happened. JARVIS will not repeat it on its own.</p>
      <ul>
        {items.map((r) => (
          <li key={r.id}>
            <p><span className="mono">{r.task_id.slice(0, 8)}</span>: {r.reason}.</p>
            <div className="row">
              <Button onClick={() => onResolve(r.id, "retry")} aria-label={`Run ${r.task_id.slice(0, 8)} again`}>It did not happen: run again</Button>
              <Button onClick={() => onResolve(r.id, "happened")} aria-label={`Mark ${r.task_id.slice(0, 8)} as done`}>It happened: mark done</Button>
              <Button onClick={() => onResolve(r.id, "fail")} aria-label={`Give up on ${r.task_id.slice(0, 8)}`}>Give up</Button>
            </div>
          </li>
        ))}
      </ul>
    </div>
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

export function AgentsPanel({ ag, onRequest, onRetire }: { ag: AgentsView | null; onRequest: (profile: string, hours: number) => void; onRetire: (id: string) => void }) {
  const [profile, setProfile] = useState("");
  const [hours, setHours] = useState("2");
  if (!ag) return null;
  const chosen = profile || ag.profiles[0]?.name || "";
  return (
    <>
      <p>{ag.profiles.length} agent profiles are defined. <span className="note">{ag.reason}.</span> An agent holds permissions only and runs nothing yet.</p>
      <form className="row" aria-label="Create an agent" onSubmit={(e) => { e.preventDefault(); const h = Number(hours); if (chosen && Number.isInteger(h) && h >= 1 && h <= 24) onRequest(chosen, h); }}>
        <label>Profile <select value={chosen} onChange={(e) => setProfile(e.target.value)}>{ag.profiles.map((p) => <option key={p.name} value={p.name}>{p.name}</option>)}</select></label>
        <label>Hours (1 to 24) <input type="number" min={1} max={24} value={hours} onChange={(e) => setHours(e.target.value)} /></label>
        <Button type="submit">Create agent</Button>
      </form>
      <p className="note">This only sends a request to Approvals. Nothing is created until you approve it there.</p>
      {ag.live.length > 0 && (
        <table aria-label="Live agents">
          <thead><tr><th scope="col">Agent</th><th scope="col">Profile</th><th scope="col">Ends</th><th scope="col">Action</th></tr></thead>
          <tbody>{ag.live.map((a) => (
            <tr key={a.id}>
              <td className="mono">{a.id}</td><td>{a.profile}</td><td>{new Date(a.expires_at).toLocaleString()}</td>
              <td><Button onClick={() => onRetire(a.id)} aria-label={`Retire ${a.id}`}>Retire</Button></td>
            </tr>))}</tbody>
        </table>
      )}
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

export function LearningPanel({ ln, onConsent, onDelete }: { ln: LearningView | null; onConsent: (scope: string, granted: boolean) => void; onDelete: () => void }) {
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
        <p className="note">Everything is refused until you allow it, and you can take it back at any time. Allowing the first option keeps only how tasks and tool calls end (done, refused, failed or cancelled) from that moment on: never text, files or results. It is kept on this Mac for {ln.outcomes.keep_days} days, never sent anywhere and not used to train anything. The second option only records your choice.</p>
      </fieldset>
      <p>{ln.outcomes.count} outcomes kept{ln.outcomes.count >= ln.outcomes.limit ? " (the limit: nothing more is added until you delete)" : ""}. <Button onClick={onDelete} disabled={ln.outcomes.count === 0}>Delete what was collected</Button></p>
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
  const state = problem ? { word: "Could not connect", cls: "pill pill-bad" } : login ? { word: "Connected", cls: "pill pill-ok" } : { word: "Not checked yet", cls: "pill pill-idle" };
  const fail = () => setProblem("GitHub could not be reached, or it did not accept the key. Wait a few seconds before trying again.");
  return (
    <section className="slot" aria-label="GitHub connection">
      <div className="slot-head"><strong>GitHub</strong><span className="pill pill-ok">Read only</span><span className={state.cls}>{state.word}</span></div>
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
          {repos.map((r) => <li key={r.name} className="repo"><span className="plain mono">{r.name}</span> <span className={r.private ? "pill pill-warn" : "pill pill-idle"}>{r.private ? "private" : "public"}</span> <span className="note">{r.open_issues} open {r.open_issues === 1 ? "issue" : "issues"}</span></li>)}
        </ul>
      )}
    </section>
  );
}

const GOOGLE_ALLOWS = {
  gmail: "Shows the sender and subject of your newest mail. Nothing is changed.",
  calendar: "Shows the title and time of your next events. Nothing is changed.",
  calendar_write: "Lets a helper add one event, only after you approve the exact event.",
  mail_compose: "Lets a helper save one draft, only after you approve it. Nothing is ever sent.",
} as const;

/** The fixed words for a service: the state decides the colour, so the list can be scanned at a glance. */
function googleTone(s: { connected: boolean; state: string | null }): { word: string; cls: string } {
  if (s.connected) return { word: "Signed in", cls: "pill pill-ok" };
  if (s.state === "waiting") return { word: "Waiting for you in the browser", cls: "pill pill-warn" };
  if (s.state && s.state !== "connected") return { word: "Sign-in failed", cls: "pill pill-bad" };
  return { word: "Not signed in", cls: "pill pill-idle" };
}

const GOOGLE_NAMES = { gmail: "Gmail (read)", calendar: "Google Calendar (read)", calendar_write: "Google Calendar (add events you approve)", mail_compose: "Gmail (save drafts you approve)" } as const;

/** Gmail and Calendar: read, plus two optional approved writes. Signing in happens in the browser the core opens; this window never
 *  sees an address or a token, and what Google returns is shown as plain text. */
export function GooglePanel(props: {
  view: GoogleView | null;
  onBegin: (s: "gmail" | "calendar" | "calendar_write" | "mail_compose") => void;
  onDisconnect: (s: "gmail" | "calendar" | "calendar_write" | "mail_compose") => void;
  onPoll: () => void;
  onSaveClient?: (id: string, secret: string) => Promise<void>;
  onGmail: () => Promise<{ unread: number; messages: MailItem[] }>;
  onCalendar: () => Promise<{ events: CalendarItem[] }>;
}) {
  const [mail, setMail] = useState<{ unread: number; messages: MailItem[] } | null>(null);
  const [events, setEvents] = useState<CalendarItem[] | null>(null);
  const [problem, setProblem] = useState("");
  const waiting = props.view?.services.some((s) => s.state === "waiting") ?? false;
  const poll = useRef(props.onPoll);
  poll.current = props.onPoll;
  useEffect(() => {
    if (!waiting) return;
    const t = visibleInterval(() => poll.current(), 2000);
    return () => clearInterval(t);
  }, [waiting]);
  const v = props.view;
  if (!v || !v.attached) return null;
  const signed = v.services.filter((x) => x.connected).length;
  const fail = () => setProblem("Google could not be reached, or it did not accept the request. Wait a few seconds, or sign in again.");
  return (
    <section className="slot" aria-label="Google connection">
      <div className="slot-head"><strong>Gmail and Google Calendar</strong><span className="pill pill-ok">Changes only with your approval</span></div>
      <p className="note">
        Save the client id and secret of your own Google OAuth client (type desktop app) above, then sign in. The two read sign-ins show sender and
        subject and the title and time of events. The two optional sign-ins let a helper add one calendar event or save one mail draft, only after you
        approve the exact action. JARVIS never sends mail and never deletes anything.
      </p>
      {!v.client && <p className="note">Save both Google client keys first, or load the file Google gave you.</p>}
      {props.onSaveClient && (
        <div className="row">
          <label>Load client_secret file
            <input type="file" accept=".json,application/json" onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = "";
              if (!f) return;
              void f.text().then((t) => {
                const c = parseGoogleClient(t);
                if (!c) { setProblem("That file is not a Google desktop client file (client_secret….json)."); return; }
                setProblem("");
                void props.onSaveClient?.(c.id, c.secret);
              }, () => setProblem("The file could not be read."));
            }} />
          </label>
        </div>
      )}
      <p className="note" aria-live="polite">Step {v.client ? "2 of 2: sign in to the services you want" : "1 of 2: save the client keys"}. {signed} of {v.services.length} signed in.</p>
      <ul className="profiles" aria-label="Google services">
        {v.services.map((s) => {
          const t = googleTone(s);
          return (
          <li key={s.service}>
            <div className="slot-head"><strong>{GOOGLE_NAMES[s.service]}</strong><span className={t.cls}>{t.word}</span></div>
            <p className="note">{GOOGLE_ALLOWS[s.service]}</p>
            {s.state && s.state !== "waiting" && s.state !== "connected" && <p role="alert" className="problem">{s.state}.</p>}
            <div className="row">
              <Button disabled={!v.client || waiting} onClick={() => { setProblem(""); props.onBegin(s.service); }}>{s.connected ? "Sign in again" : "Sign in"}</Button>
              {s.connected && <Button onClick={() => props.onDisconnect(s.service)}>Disconnect</Button>}
              {s.connected && s.service === "gmail" && <Button onClick={() => { setProblem(""); void props.onGmail().then(setMail, fail); }}>Show unread mail</Button>}
              {s.connected && s.service === "calendar" && <Button onClick={() => { setProblem(""); void props.onCalendar().then((r) => setEvents(r.events), fail); }}>Show next events</Button>}
            </div>
          </li>
          );
        })}
      </ul>
      {problem && <p role="alert" className="problem">{problem}</p>}
      {mail && (
        <>
          <p>{mail.unread} unread in the inbox.</p>
          <ul aria-label="Newest messages">{mail.messages.map((m, i) => <li key={i}><span className="plain">{m.subject || "(no subject)"}</span> <span className="note">{m.from}</span></li>)}</ul>
        </>
      )}
      {events && (events.length === 0 ? <p>No upcoming events.</p> : (
        <ul aria-label="Next events">{events.map((e, i) => <li key={i}><span className="plain">{e.title || "(no title)"}</span> <span className="note mono">{e.start}</span></li>)}</ul>
      ))}
    </section>
  );
}

const DEVICE_WORDS: Record<string, string> = { pending: "waiting for your approval", approved: "approved", expired: "approval ended", revoked: "revoked" };

const DEVICE_CAPS = ["notify", "sync"];

/** Paired devices. A new device is only requested here; it is added after the owner approves it in Approvals. */
export function DevicesPanel({ dv, onRequest, onRevoke }: { dv: DevicesView | null; onRequest: (name: string, key: string, caps: string[], days: number) => void; onRevoke: (id: string) => void }) {
  const [name, setName] = useState("");
  const [key, setKey] = useState("");
  const [caps, setCaps] = useState<string[]>([]);
  const [days, setDays] = useState("30");
  if (!dv) return null;
  const d = Number(days);
  const ok = name.trim() !== "" && /^[0-9a-fA-F]{64}$/.test(key.trim()) && Number.isInteger(d) && d >= 1 && d <= 30;
  return (
    <>
      <p>{dv.devices.length === 0 ? "No device is paired." : `${dv.devices.length} ${dv.devices.length === 1 ? "device is" : "devices are"} known.`} <span className="note">{dv.reason}.</span> A paired device receives nothing yet.</p>
      <form className="slot" aria-label="Add a device" onSubmit={(e) => { e.preventDefault(); if (ok) { onRequest(name.trim(), key.trim(), caps, d); setName(""); setKey(""); setCaps([]); } }}>
        <div className="row">
          <label>Name <input value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></label>
          <label>Public key (64 hex characters) <input value={key} spellCheck={false} autoComplete="off" onChange={(e) => setKey(e.target.value)} /></label>
          <label>Days (1 to 30) <input type="number" min={1} max={30} value={days} onChange={(e) => setDays(e.target.value)} /></label>
        </div>
        <fieldset className="choices">
          <legend>What it may do</legend>
          {DEVICE_CAPS.map((c) => (
            <label key={c} className="check"><input type="checkbox" checked={caps.includes(c)} onChange={(e) => setCaps(e.target.checked ? [...caps, c] : caps.filter((x) => x !== c))} /> {c}</label>
          ))}
        </fieldset>
        <Button type="submit" disabled={!ok}>Add device</Button>
        <p className="note">This only sends a request to Approvals. Nothing is paired until you approve it there.</p>
      </form>
      {dv.devices.length > 0 && (
        <table aria-label="Paired devices">
          <thead><tr><th scope="col">Device</th><th scope="col">State</th><th scope="col">May</th><th scope="col">Action</th></tr></thead>
          <tbody>
            {dv.devices.map((x) => (
              <tr key={x.id}>
                <td><span className="plain">{x.name}</span> <span className="note mono">{x.id.slice(0, 12)}</span></td>
                <td>{DEVICE_WORDS[x.state] ?? x.state}</td>
                <td className="mono">{x.capabilities.join(", ") || "nothing"}</td>
                <td>{x.state !== "revoked" && <Button onClick={() => onRevoke(x.id)} aria-label={`Revoke ${x.name}`}>Revoke</Button>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
