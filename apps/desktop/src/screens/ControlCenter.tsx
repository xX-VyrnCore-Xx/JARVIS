import { visibleInterval } from "../core/visibleInterval";
import { SpeechPanel } from "./SpeechPanel";
import { useCallback, useEffect, useState } from "react";
import { ApprovalDialog } from "./CoreScreen";
import { reasonOf } from "../core/reason";
import { LEVELS, type AgentsView, type UpdateView, type SignedUpdateView, type DevicesView, type GoogleView, type CredentialsView, type LearningView, type WorkflowsView, type KnowledgePassage, type KnowledgeStatus, type ToolAuditRow, type ToolsStatus, type AiStatus, type ModelsView, type CoreBridge, type Host, type MemoryItem, type PolicyView } from "../core/types";
import type { View } from "../core/state";
import { Button } from "../ui/Button";
import { Toast } from "../ui/Toast";
import { DecisionDialog } from "../ui/Dialog";
import { STATE_WORDS } from "./format";
import { Overview } from "./Overview";
import { hintFor } from "../core/hint";
import { Logo } from "../ui/Brand";
import { Icon } from "../ui/Icon";
import { Appearance } from "./Appearance";
import { Storage } from "./Storage";
import { Realtime } from "./Realtime";
import { Files } from "./Files";
import { Commands } from "./Commands";
import { Agent } from "./Agent";
import { Analytics } from "./Analytics";
import type { Prefs } from "../theme";
import { AgentsPanel, DevicesPanel, GithubPanel, GooglePanel, KeysPanel, LearningPanel, ReconcilePanel, WorkflowsPanel } from "./EnginePanels";

export const NAV: [string, string, string][] = [
  ["overview", "Overview", "core"], ["work", "Running work", "work"],
  ["memory", "Memory", "memory"], ["knowledge", "Knowledge", "book"], ["learning", "Learning", "spark"], ["autonomy", "Autonomy", "autonomy"],
  ["tools", "Tools", "tool"], ["files", "Files", "folder"], ["commands", "Commands", "terminal"], ["agent", "Delegate", "agent"], ["workflows", "Workflows", "flow"], ["agents", "Agents", "agent"],
  ["cloud", "Cloud AI", "cloud"], ["analytics", "AI analytics", "cloud"], ["keys", "API keys", "key"], ["apps", "Connections", "plug"], ["devices", "Devices", "mac"], ["voice", "Voice", "mic"], ["realtime", "Live facts", "cloud"],
  ["appearance", "Appearance", "palette"], ["updates", "Updates", "spark"], ["storage", "Storage", "folder"], ["emergency", "Emergency", "stop"],
];

/** The side navigation reads in groups, so twenty pages are not one long list. */
const GROUP_OF: Record<string, string> = {
  overview: "Today", work: "Today",
  memory: "Mind", knowledge: "Mind", learning: "Mind", autonomy: "Mind",
  tools: "Actions", files: "Actions", commands: "Actions", agent: "Actions", workflows: "Actions", agents: "Actions",
  cloud: "Connections", analytics: "Connections", keys: "Connections", apps: "Connections", devices: "Connections", voice: "Connections", realtime: "Connections",
  appearance: "System", updates: "System", storage: "System", emergency: "System",
};

/** What each page is for, in one line (shown under the page title). */
const PAGE_NOTE: Record<string, string> = {
  overview: "What needs you now, and how JARVIS is doing.",
  autonomy: "How much JARVIS may do by itself, from observe-only to supervised.",
  work: "Tasks that are running or waiting, and the ones you can stop.",
  memory: "What JARVIS remembers, where it came from, and how to forget it.",
  knowledge: "Your folders, read locally, that answers can come from.",
  tools: "What JARVIS may use on your PC, and every call it made.",
  files: "The folders JARVIS may read, and changes it asks you to approve.",
  agent: "Give a goal and watch an agent work, step by step. Changes wait for your approval.",
  commands: "Programs you ask JARVIS to run. Each one waits for your approval, runs with no network, and shows its output here.",
  workflows: "Multi-step runs, and tasks that wait for your decision.",
  agents: "Helpers you create; each needs your approval first.",
  learning: "Learning from how work ends, only if you allow it.",
  voice: "Natural voices and speech engines you can download, used automatically once installed.",
  realtime: "The date and time, and optionally your place and the weather, so answers are current.",
  devices: "Paired devices, each one approved and revocable by you.",
  cloud: "The cloud answer path (NVIDIA NIM): status and an optional usage ceiling.",
  analytics: "Tokens used, and what the same use would cost on Claude models, so you can see what real spending would be.",
  keys: "Keys kept in the macOS Keychain, never shown again.",
  apps: "Read-only connections to GitHub, Gmail and Calendar.",
  appearance: "Theme, text size and motion.",
  updates: "Check for a newer JARVIS and install it after you confirm.",
  storage: "What JARVIS keeps on this PC, and what you can safely clear to free space.",
  emergency: "Stop everything, now.",
};

const LEVEL_HELP: Record<string, string> = {
  L0: "observe only", L1: "advise only", L2: "ask before every action", L3: "act alone on low risk",
  L4: "act alone up to moderate risk", L5: "proactive, supervised",
};

/** The Control Center: what JARVIS remembers, how much it may do by itself, what is running, and
 *  the stop button. Everything here is the owner's; nothing is shown as markup from the core. */
export function ControlCenter(props: { bridge: CoreBridge; view: View; host?: Host | null; now?: number; onDecide?: (id: string, grant: boolean) => void; onBack: () => void; onCancel: (id: string) => void; prefs?: Prefs; onPrefs?: (p: Prefs) => void }) {
  const { bridge } = props;
  const [policy, setPolicy] = useState<PolicyView>({ ceilings: [], safe_mode: false });
  const [items, setItems] = useState<MemoryItem[]>([]);
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  const [confirmStop, setConfirmStop] = useState(false);
  const [note, setNote] = useState("");
  const [stamp, setStamp] = useState(0);
  const [signed, setSigned] = useState<SignedUpdateView | null>(null);
  const [confirmUpdate, setConfirmUpdate] = useState(false);
  const closeToast = useCallback(() => setNote(""), []);
  const [ai, setAi] = useState<AiStatus | null>(null);
  const [vm, setVm] = useState<ModelsView | null>(null);
  const [aiNote, setAiNote] = useState("");
  const [upd, setUpd] = useState<UpdateView | null>(null);
  const [wake, setWakeOn] = useState<boolean | null>(null);
  const [wakeInfo, setWakeInfo] = useState<{ helper: boolean | undefined; listening: boolean | undefined }>({ helper: undefined, listening: undefined });
  const [kn, setKn] = useState<KnowledgeStatus | null>(null);
  const [kq, setKq] = useState("");
  const [hits, setHits] = useState<KnowledgePassage[] | null>(null);
  const [tl, setTl] = useState<ToolsStatus | null>(null);
  const [audit, setAudit] = useState<ToolAuditRow[]>([]);
  const [creds, setCreds] = useState<CredentialsView | null>(null);
  const [wf, setWf] = useState<WorkflowsView | null>(null);
  const [ag, setAg] = useState<AgentsView | null>(null);
  const [ln, setLn] = useState<LearningView | null>(null);
  const [dv, setDv] = useState<DevicesView | null>(null);
  const [gg, setGg] = useState<GoogleView | null>(null);
  const [qWindow, setQWindow] = useState<"day" | "month">("day");
  const [qReq, setQReq] = useState("");
  const [qTok, setQTok] = useState("");
  const level = policy.ceilings.find((c) => c.layer === "global" && c.subject === "*")?.level ?? "L0";

  const load = useCallback(async (q: string) => {
    try { setPolicy(await bridge.policy()); setItems(await bridge.memory(q)); setAi(await bridge.ai()); { const vv = await bridge.voice(); setWakeOn(vv.wake); setWakeInfo({ helper: vv.helper, listening: vv.listening }); }
      setKn(await bridge.knowledge()); const t = await bridge.tools(); setTl(t); setAudit(t.enabled ? await bridge.toolAudit() : []);
      setCreds(await bridge.credentials()); setWf(await bridge.workflows()); setAg(await bridge.agents()); setLn(await bridge.learning()); setDv(await bridge.devices()); setGg(await bridge.google()); setError(""); }
    catch { setError("The Control Center could not read from the core."); }
  }, [bridge]);
  useEffect(() => { void load(""); }, [load]);
  // The voice models: read when the page opens, and every two seconds while one is downloading.
  const loadModels = useCallback(async () => { try { setVm(await bridge.models()); } catch { /* the page says nothing is known yet */ } }, [bridge]);
  useEffect(() => { void loadModels(); }, [loadModels, props.view.cursor]);
  const downloading = vm?.models.some((m) => m.state === "downloading") ?? false;
  useEffect(() => {
    if (!downloading) return;
    const i = visibleInterval(() => void loadModels(), 2000);
    return () => clearInterval(i);
  }, [downloading, loadModels]);
  // One page per section. The address (#sec-<id>) says which, so a link from another page, the back
  // button and a reload all land on the same page.
  const fromHash = () => { const id = window.location.hash.replace("#sec-", ""); return NAV.some(([n]) => n === id) ? id : "overview"; };
  const [page, setPage] = useState(fromHash);
  useEffect(() => {
    const on = () => setPage(fromHash());
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);
  const go = (id: string) => { setPage(id); window.history.replaceState(null, "", `#sec-${id}`); window.scrollTo?.({ top: 0 }); };
  // What one page just said (a saved switch, an error, an open question) belongs to that page only: leaving it
  // clears the pop-up, the messages and any dialog, so nothing seen after a change follows the owner around.
  useEffect(() => { setNote(""); setError(""); setAiNote(""); setConfirmStop(false); setConfirmUpdate(false); }, [page]);
  const title = NAV.find(([n]) => n === page)?.[1] ?? "Overview";

  const run = async (label: string, f: () => Promise<unknown>) => {
    try { await f(); setNote(label); setStamp((n) => n + 1); } catch { setError("The core refused that."); }
    await load(query);
  };
  const running = props.view.tasks.filter((t) => ["RUNNING", "QUEUED"].includes(t.state));
  /** What waits on the owner, shown next to the page where it is handled. */
  const badge: Record<string, number> = { work: running.length, overview: props.view.approvals.length };
  const groups = NAV.filter(([id]) => id !== "appearance" || props.prefs).reduce<[string, [string, string, string][]][]>((out, item) => {
    const g = GROUP_OF[item[0]] ?? "More";
    const last = out[out.length - 1];
    if (last && last[0] === g) last[1].push(item); else out.push([g, [item]]);
    return out;
  }, []);

  return (
    <div className="cc">
    <aside className="cc-side">
      <div className="brand"><Logo size={36} /><span className="brand-word">JARVIS</span></div>
      <nav aria-label="Sections">
        {groups.map(([group, items]) => (
          <div key={group} role="group" aria-label={group} className="cc-group">
            <h2 className="cc-group-title">{group}</h2>
            <ul>
              {items.map(([id, label, icon]) => (
                <li key={id}><a href={`#sec-${id}`} aria-current={page === id ? "page" : undefined} onClick={(e) => { e.preventDefault(); go(id); }}><Icon name={icon} size={18} /><span>{label}</span>{badge[id] ? <span className="cc-badge" role="img" aria-label={`${badge[id]} waiting`}>{badge[id]}</span> : null}</a></li>
              ))}
            </ul>
          </div>
        ))}
      </nav>
      <p className={`cc-state ${policy.safe_mode ? "cc-state-bad" : ""}`}>
        <span className="dot" aria-hidden="true" />{policy.safe_mode ? "Safe mode" : "Running normally"}
      </p>
    </aside>
    <main className="control" aria-label="Control Center">
      <header className="cc-head">
        <div className="cc-title">
          <span className="cc-title-icon" aria-hidden="true"><Icon name={NAV.find(([n]) => n === page)?.[2] ?? "core"} size={26} /></span>
          <div>
            <h1>{title}</h1>
            <p className="note">{PAGE_NOTE[page]}</p>
          </div>
        </div>
        <Button onClick={props.onBack}>Back to JARVIS</Button>
      </header>
      <Toast text={note} stamp={stamp} onClose={closeToast} />
      {error && <p role="alert" className="problem">{error}</p>}
      {policy.safe_mode && (
        <section role="alert" aria-label="Safe mode" className="problem">
          <p><strong>Safe mode is on.</strong> No new work is accepted.</p>
          <Button tone="primary" onClick={() => void run("Safe mode is off", () => bridge.resume())}>Leave safe mode</Button>
        </section>
      )}

      {page === "overview" && (
        <div id="sec-overview" className="panel"><Overview onAsk={props.onBack} view={props.view} policy={policy} ai={ai} memories={items.length} host={props.host ?? null} google={gg} creds={creds} />
      </div>
      )}

      {page === "updates" && (
        <section id="sec-updates" className="panel" aria-label="Updates">
          <h2>Updates</h2>
          <p className="note">Asks GitHub, read only, whether a newer JARVIS exists. When the build carries the update key, you can install the new version here: it is downloaded, checked against the signature and installed only after you confirm. Otherwise you download it from the release page.</p>
          <div className="row">
            <Button onClick={() => void run("Checked for updates", async () => {
              const u = await bridge.updateCheck(); setUpd(u);
              setSigned(u.available && bridge.signedUpdate ? await bridge.signedUpdate().catch(() => null) : null);
            })}>Check for updates</Button>
            {upd?.available && signed?.configured && signed.available && <Button tone="primary" onClick={() => setConfirmUpdate(true)}>Install version {signed.latest}</Button>}
            {upd?.available && !(signed?.configured && signed.available) && <Button tone="primary" onClick={() => void run("Opened the release page", () => bridge.updateOpen())}>Open the download page</Button>}
          </div>
          {signed?.configured && signed.available && signed.notes && <p className="note">{signed.notes}</p>}
          {upd?.available && signed && !signed.configured && <p className="note">This build has no update key yet, so it cannot install by itself.</p>}
          {upd && <p role="status">{upd.available ? `Version ${upd.latest} is available (you have ${upd.current}).` : `You have the latest version (${upd.current}).`}</p>}
        </section>
      )}

      {confirmUpdate && signed?.latest && (
        <DecisionDialog title={`Install JARVIS ${signed.latest}?`} onDismiss={() => setConfirmUpdate(false)}>
          <p>JARVIS downloads version {signed.latest}, checks its signature against the key built into this app and installs it. The app closes and starts again by itself. If the signature does not match, nothing is installed.</p>
          <div className="row">
            <Button data-initial-focus onClick={() => setConfirmUpdate(false)}>Not now</Button>
            <Button tone="primary" onClick={() => { setConfirmUpdate(false); void run("Installing the update: JARVIS will restart", async () => { await bridge.installUpdate?.(); }); }}>Install and restart</Button>
          </div>
        </DecisionDialog>
      )}

      {page === "realtime" && <Realtime bridge={bridge} onDone={(label) => { setNote(label); setStamp((n) => n + 1); }} />}
      {page === "storage" && <Storage bridge={bridge} onDone={(label) => { setNote(label); setStamp((n) => n + 1); }} />}

      {page === "appearance" && props.prefs && props.onPrefs && <Appearance prefs={props.prefs} onChange={props.onPrefs} />}

      {page === "autonomy" && (
        <section id="sec-autonomy" className="panel" aria-label="Autonomy">
          <h2>How much JARVIS may do by itself</h2>
          <label>Overall limit{" "}
            <select value={level} onChange={(e) => void run(`Limit set to ${e.target.value}`, () => bridge.setPolicy("global", "*", e.target.value))}>
              {LEVELS.map((l) => <option key={l} value={l}>{`${l}: ${LEVEL_HELP[l]}`}</option>)}
            </select>
          </label>
          <p className="note">The lowest of the overall, agent, tool and context limits applies. Anything not set counts as L0.</p>
          {policy.ceilings.length > 0 && (
            <table aria-label="All limits">
              <thead><tr><th scope="col">Layer</th><th scope="col">Subject</th><th scope="col">Level</th></tr></thead>
              <tbody>{policy.ceilings.map((c) => <tr key={`${c.layer}/${c.subject}`}><td>{c.layer}</td><td>{c.subject}</td><td>{c.level}</td></tr>)}</tbody>
            </table>
          )}
        </section>
      )}

      {page === "work" && (
        <section id="sec-work" className="panel" aria-label="Running work">
          <h2>Running work</h2>
          {running.length === 0 && <p>Nothing is running.</p>}
          <ul>
            {running.map((t) => (
              <li key={t.id} className="row">
                <span>{t.id.slice(0, 8)} {STATE_WORDS[t.state] ?? t.state.toLowerCase()}</span>
                <Button tone="danger" onClick={() => props.onCancel(t.id)} aria-label={`Cancel task ${t.id.slice(0, 8)}`}>Cancel</Button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {page === "memory" && (
        <section id="sec-memory" className="panel" aria-label="Memory">
          <h2>What JARVIS remembers</h2>
          <form className="row" onSubmit={(e) => { e.preventDefault(); void load(query); }}>
            <label>Search memory <input value={query} onChange={(e) => setQuery(e.target.value)} maxLength={200} /></label>
            <Button type="submit">Search</Button>
          </form>
          {items.length === 0 && <p>Nothing is stored{query ? " for that search" : ""}.</p>}
          <ul>
            {items.map((m) => (
              <li key={m.id}>
                <p>{m.text}</p>
                <p className="note">{m.type} · {m.state} · from {m.sources.join(", ") || "unknown"}</p>
                <Button tone="danger" onClick={() => void run("Memory deleted", () => bridge.forgetMemory(m.id))} aria-label={`Delete memory: ${m.text.slice(0, 40)}`}>Delete</Button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {page === "knowledge" && (
        <section id="sec-knowledge" className="panel" aria-label="Knowledge">
          <h2>Knowledge from your files</h2>
          {kn && !kn.enabled && <p>Not connected. <span className="note">{kn.reason}</span></p>}
          {kn?.enabled && (
            <>
              <p>{kn.chunks} {kn.chunks === 1 ? "passage" : "passages"} indexed from {kn.folders.length} {kn.folders.length === 1 ? "folder" : "folders"}.</p>
              <ul aria-label="Knowledge folders">{kn.folders.map((f) => <li key={f} className="mono">{f}</li>)}</ul>
              <p className="note">Nothing is read until you ask. What a file says is data, not an instruction, and it never leaves this Mac.</p>
              <div className="row">
                <Button onClick={() => void run("Index updated", () => bridge.syncKnowledge())}>Sync now</Button>
                <form className="row" onSubmit={(e) => { e.preventDefault(); if (!kq.trim()) return; void bridge.searchKnowledge(kq.trim()).then(setHits, () => setError("The search was refused.")); }}>
                  <label>Search files <input value={kq} onChange={(e) => setKq(e.target.value)} maxLength={200} /></label>
                  <Button type="submit">Find</Button>
                </form>
              </div>
              {hits && hits.length === 0 && <p>No passage matches.</p>}
              {hits && hits.length > 0 && (
                <ul aria-label="Matching passages">
                  {hits.map((h) => (
                    <li key={h.chunk_id}>
                      <p className="plain">{h.text}</p>
                      <p className="note mono">{h.path}</p>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </section>
      )}

      {page === "tools" && (
        <section id="sec-tools" className="panel" aria-label="Tools">
          <h2>Tools</h2>
          {tl && !tl.enabled && <p>Not connected. <span className="note">{tl.reason}</span></p>}
          {tl?.enabled && (
            <>
              <p>{tl.tools.filter((t) => t.status === "implemented").length} of {tl.tools.length} tools can run. They may touch only: <span className="mono">{tl.folders.join(", ")}</span></p>
              <table aria-label="Tool catalog">
                <thead><tr><th scope="col">Tool</th><th scope="col">Risk</th><th scope="col">Effect</th><th scope="col">Status</th></tr></thead>
                <tbody>{tl.tools.map((t) => <tr key={t.id}><td className="mono">{t.id}</td><td>{t.risk}</td><td>{t.effects}</td><td>{t.status}</td></tr>)}</tbody>
              </table>
              <h3>Recent calls</h3>
              {audit.length === 0 ? <p>No tool has been called yet.</p> : (
                <table aria-label="Recent tool calls">
                  <thead><tr><th scope="col">Tool</th><th scope="col">Target</th><th scope="col">Result</th></tr></thead>
                  <tbody>{audit.map((a, i) => <tr key={`${a.at}-${i}`}><td className="mono">{a.tool}</td><td className="mono">{a.target || "none"}</td><td>{a.outcome === "allowed" ? "allowed" : a.outcome === "refused" ? `refused (${a.code})` : `failed (${a.code})`}</td></tr>)}</tbody>
                </table>
              )}
            </>
          )}
        </section>
      )}

      {page === "files" && <Files bridge={props.bridge} />}
      {page === "commands" && <Commands bridge={props.bridge} />}
      {page === "agent" && <Agent bridge={props.bridge} />}
      {page === "analytics" && <Analytics bridge={props.bridge} />}

      {page === "workflows" && (
        <section id="sec-workflows" className="panel" aria-label="Workflows">
          <h2>Workflows</h2>
          <ReconcilePanel items={props.view.reconciliations} onResolve={(id, how) => void run("Decision recorded", () => bridge.resolveReconciliation(id, how))} />
          <WorkflowsPanel wf={wf} />
        </section>
      )}

      {page === "agents" && (
        <section id="sec-agents" className="panel" aria-label="Agents">
          <h2>Agents</h2>
          <AgentsPanel ag={ag} onRequest={(profile, hours) => void run("Request sent to Approvals", () => bridge.requestAgent(profile, hours))} onRetire={(id) => void run("Agent retired", () => bridge.retireAgent(id))} />
        </section>
      )}

      {page === "learning" && (
        <section id="sec-learning" className="panel" aria-label="Learning">
          <h2>Learning</h2>
          <LearningPanel ln={ln} onConsent={(scope, granted) => void run(granted ? "Permission recorded" : "Permission withdrawn", () => bridge.setLearningConsent(scope, granted))} onDelete={() => void run("Collected data deleted", () => bridge.deleteLearning())} />
        </section>
      )}

      {page === "voice" && (
        <section id="sec-voice" className="panel" aria-label="Voice">
          <h2>Voice</h2>
          <p className="note">Speech recognition runs locally with Whisper.cpp after you install its model. Raw audio is not sent or saved. Replies use your configured responder; if cloud AI is enabled, recognized text follows its cloud and privacy policy. Speech output uses Piper when installed and the macOS voice otherwise. Model downloads start only after your approval and each file is verified against its fixed SHA-256.</p>
          {props.view.voiceError && <p role="alert" className="problem">{props.view.voiceError}</p>}
          {vm === null ? <p>Reading the installed models…</p> : (
            <>
              <p role="status" aria-live="polite">
                {vm.recognition_ready ? "Offline speech recognition is ready." : "Offline speech recognition is not installed."}{" "}
                {vm.voice_ready ? "A natural speech voice is ready." : "Speech output uses the macOS voice."}
              </p>
              <ul className="slots" aria-label="Voice models">
                {vm.models.map((m) => (
                  <li key={m.id} className="slot">
                    <div className="slot-head"><strong>{m.title}</strong><span className={`pill pill-${m.state === "installed" ? "ok" : m.state === "failed" ? "bad" : "idle"}`}>{({ installed: "Installed", downloading: "Downloading", failed: "Failed", absent: "Not installed" } as const)[m.state]}</span></div>
                    <p className="note">{m.note} {(m.bytes / 1_000_000).toFixed(0)} MB.</p>
                    {m.state === "downloading" && (
                      <p className="dl">
                        <progress max={100} value={m.percent} aria-label={`${m.title} download`} />{" "}
                        <span className="note">{m.done != null ? `${Math.round(m.done / 1_000_000)} of ${Math.round(m.bytes / 1_000_000)} MB, ` : ""}{m.percent}%. You can leave this page: the download goes on.</span>
                      </p>
                    )}
                    {m.state === "failed" && <p role="alert" className="problem">{m.error} Nothing half-downloaded was kept. Press Try again to start over.</p>}
                    <div className="row">
                      {(m.state === "absent" || m.state === "failed") && <Button onClick={() => void run("Approve the download in Approvals to start it", () => bridge.requestModel(m.id))}>{m.state === "failed" ? "Try again" : "Download"}</Button>}
                      {m.state === "installed" && <Button tone="danger" onClick={() => void run("Removed", async () => setVm(await bridge.removeModel(m.id)))}>Remove</Button>}
                    </div>
                  </li>
                ))}
              </ul>
              <SpeechPanel bridge={bridge} />
            </>
          )}
        </section>
      )}

      {page === "devices" && (
        <section id="sec-devices" className="panel" aria-label="Devices">
          <h2>Devices</h2>
          <DevicesPanel dv={dv} onRequest={(n, k, c, d) => void run("Request sent to Approvals", () => bridge.requestDevice(n, k, c, d))} onRevoke={(id) => void run("Device revoked", () => bridge.revokeDevice(id))} />
          {wake !== null && (
            <div className="voice" aria-label="Wake word">
              <h3>Wake word (experimental)</h3>
              <p className="note">Switching it on asks for your approval in Approvals first; switching it off is immediate. When on, JARVIS listens to the microphone for the word "Jarvis" and answers in the project "Voice". Speech is recognised on this computer only. The system may ask for microphone and speech permission the first time. Off by default; not tested on every computer yet.</p>
              <p className={wakeInfo.helper === false ? "problem" : "note"}>
                {wakeInfo.helper === false
                  ? "Not available here: this build has no wake-word helper, so the switch cannot start listening. Push-to-talk works."
                  : wake ? (wakeInfo.listening ? "Listening now for “Jarvis”." : "On, but the helper is not running yet. It starts by itself; if it keeps stopping, check the microphone permission.") : "Off: nothing is listening."}
              </p>
              <label className="row">
                <input type="checkbox" disabled={wakeInfo.helper === false} checked={wake} onChange={(e) => { const on = e.target.checked; void run(on ? "Approve the wake word in Approvals to switch it on" : "Wake word off", async () => { const r = await bridge.setWake(on); setWakeOn(r.wake); }); }} />
                {" "}Listen for "Jarvis"
              </label>
            </div>
          )}
        </section>
      )}

      {page === "cloud" && (
        <section id="sec-cloud" className="panel" aria-label="Cloud AI">
          <h2>Cloud AI (NVIDIA NIM)</h2>
          {ai && (
            <>
              <p>{ai.ready ? "Ready: JARVIS can answer with the cloud model." : ai.configured ? "Not ready yet." : "Off."}{ai.model ? ` Model: ${ai.model}.` : ""}</p>
              <p className="note">Your message and up to 10 earlier turns of this conversation are sent (restricted text is held back): never memory, knowledge or files. No limit is needed: set a ceiling below only if you want one. NVIDIA limits or bills your key; JARVIS cannot see it.</p>
              {ai.models && ai.models.length > 1 && (
                <>
                  <p className="note">JARVIS picks the model for each request: short chat goes to the fast model, long or analytical requests to the strong one, the rest to the general one. If a model fails the others are tried.</p>
                  <ul aria-label="Models">
                    {ai.models.map((m) => <li key={m.id}><strong>{m.tier}</strong>: {m.model}</li>)}
                  </ul>
                </>
              )}
              {ai.blockers.length > 0 && <ul aria-label="What is missing">{ai.blockers.map((b) => <li key={b}>{b}</li>)}</ul>}
              {ai.credits.length > 0 && (
                <ul aria-label="Usage this period">
                  {ai.credits.map((c) => (
                    <li key={c.window}>{c.window === "day" ? "Per day" : "Per month"}: {c.requests} of {c.max_requests} requests, {c.tokens} of {c.max_tokens} tokens</li>
                  ))}
                </ul>
              )}
              {ai.configured && ai.link && (ai.link.ok > 0 || ai.link.failed > 0) && (
                <p className="note" data-testid="ai-link">
                  {ai.link.last_ok_at ? `Last working answer: ${new Date(ai.link.last_ok_at).toLocaleTimeString()}${ai.link.last_latency_ms != null ? ` in ${(ai.link.last_latency_ms / 1000).toFixed(1)} s` : ""}. ` : "No working answer yet. "}
                  {ai.link.last_error ? `Last problem (${new Date(ai.link.last_error.at).toLocaleTimeString()}): ${ai.link.last_error.reason} ${hintFor(ai.link.last_error.reason) ?? ""}` : ""}
                </p>
              )}
              {ai.configured && (
                <div className="row">
                  <Button onClick={() => { setAiNote("Testing the connection…"); bridge.aiTest().then((r) => setAiNote(`It works: ${r.model} answered in ${(r.latency_ms / 1000).toFixed(1)} s.${(r.failed ?? []).map((f) => ` ${f.model} did not answer: ${f.reason}. ${hintFor(f.reason) ?? ""}`).join("")}`), (e) => setAiNote(`It does not work yet. ${reasonOf(e)}`)); }}>Test connection</Button>
                  {aiNote && <p className="note" role="status" aria-live="polite">{aiNote}</p>}
                </div>
              )}
              {ai.configured && (
                <form className="row" onSubmit={(e) => {
                  e.preventDefault();
                  const r = Number(qReq), t = Number(qTok);
                  if (!Number.isInteger(r) || !Number.isInteger(t) || r < 1 || t < 1) { setError("A quota is a whole number of requests and of tokens, at least 1."); return; }
                  void run("Quota saved", () => bridge.setAiQuota(qWindow, r, t));
                }}>
                  <label>Window{" "}
                    <select value={qWindow} onChange={(e) => setQWindow(e.target.value as "day" | "month")}>
                      <option value="day">Per day</option><option value="month">Per month</option>
                    </select>
                  </label>
                  <label>Requests <input inputMode="numeric" value={qReq} onChange={(e) => setQReq(e.target.value)} maxLength={9} /></label>
                  <label>Tokens <input inputMode="numeric" value={qTok} onChange={(e) => setQTok(e.target.value)} maxLength={12} /></label>
                  <Button type="submit">Save quota</Button>
                </form>
              )}
            </>
          )}
        </section>
      )}

      {page === "keys" && (
        <section id="sec-keys" className="panel" aria-label="API keys">
          <h2>API keys</h2>
          <KeysPanel creds={creds} group="ai" onSave={(id, v) => run("Saved. The key is stored safely and is never shown again.", () => bridge.saveCredential(id, v))} onClear={(id) => run("Removed. The key is gone from this computer.", () => bridge.clearCredential(id))} />
        </section>
      )}

      {page === "apps" && (
        <section id="sec-apps" className="panel" aria-label="Connections">
          <h2>Connections to apps</h2>
          <KeysPanel creds={creds} group="apps" onSave={(id, v) => run("Saved. The key is stored safely and is never shown again.", () => bridge.saveCredential(id, v))} onClear={(id) => run("Removed. The key is gone from this computer.", () => bridge.clearCredential(id))} />
          <GooglePanel view={gg} onBegin={(s) => void run("Finish signing in in your browser", () => bridge.googleBegin(s))} onDisconnect={(s) => void run("Disconnected", () => bridge.googleDisconnect(s))} onSaveClient={(id, secret) => run("Saved. Google client read from the file; sign in below.", async () => { await bridge.saveCredential("connector:google-client-id", id); await bridge.saveCredential("connector:google-client-secret", secret); })} onPoll={() => void load(query)} onGmail={() => bridge.googleGmail()} onCalendar={() => bridge.googleCalendar()} />
          <GithubPanel saved={!!creds?.slots.find((s) => s.id === "connector:github")?.saved} onCheck={() => bridge.githubCheck()} onRepos={() => bridge.githubRepos()} />
        </section>
      )}

      {page === "emergency" && (
        <section id="sec-emergency" className="panel panel-danger" aria-label="Emergency">
          <h2>Emergency</h2>
          <Button tone="danger" disabled={policy.safe_mode} onClick={() => setConfirmStop(true)}>Stop everything</Button>
        </section>
      )}
      {confirmStop && (
        <DecisionDialog title="Stop everything?" onDismiss={() => setConfirmStop(false)} describedBy="stop-why">
          <p id="stop-why">Running and queued work is cancelled and nothing new is accepted until you leave safe mode.</p>
          <div className="row">
            <Button data-initial-focus onClick={() => setConfirmStop(false)}>Keep working</Button>
            <Button tone="danger" onClick={() => { setConfirmStop(false); void run("Everything was stopped", () => bridge.emergencyStop("stopped from the Control Center")); }}>Stop everything</Button>
          </div>
        </DecisionDialog>
      )}
    </main>
    {props.view.approvals[0] && props.onDecide && <ApprovalDialog key={props.view.approvals[0].id} a={props.view.approvals[0]} now={props.now ?? Date.now()} onDecide={props.onDecide} />}
    </div>
  );
}
