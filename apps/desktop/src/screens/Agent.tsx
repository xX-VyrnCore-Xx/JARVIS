import { visibleInterval } from "../core/visibleInterval";
import { useCallback, useEffect, useState } from "react";
import type { AgentView, ControlBridge, SkillInfo } from "../core/types";
import { Button } from "../ui/Button";
import { Live } from "../ui/Live";

const ENDINGS: Record<string, string> = { done: "Finished", stopped: "Stopped", failed: "Ended early" };

/** Give JARVIS a goal and watch it work, step by step. The agent can only use the tools of its role,
 *  anything that changes something waits for you in Approvals, and what it reads comes back here as
 *  plain text (never turned into elements, never an instruction). */
export function Agent({ bridge, pollMs = 1000 }: { bridge: ControlBridge; pollMs?: number }) {
  const [view, setView] = useState<AgentView | null>(null);
  const [role, setRole] = useState("");
  const [goal, setGoal] = useState("");
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState("");
  const [hosts, setHosts] = useState<string[]>([]);
  const [host, setHost] = useState("");
  const [screenCloud, setScreenCloud] = useState(false);
  const [memoryCloud, setMemoryCloud] = useState(false);
  const [calendarCloud, setCalendarCloud] = useState(false);
  const [mailCloud, setMailCloud] = useState(false);
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [skillValues, setSkillValues] = useState<Record<string, Record<string, string>>>({});
  const [reminders, setReminders] = useState<{ id: string; due: number; text: string }[]>([]);
  const [denied, setDenied] = useState<string[]>([]);
  const [program, setProgram] = useState("");

  const refresh = useCallback(async () => { try { setView(await bridge.agent()); } catch { setProblem("The core did not answer."); } }, [bridge]);
  const loadHosts = useCallback(async () => { try { const t = await bridge.tools(); setHosts(t.web_hosts ?? []); setScreenCloud(t.screen_cloud === true); setMemoryCloud(t.memory_cloud === true); setCalendarCloud(t.calendar_cloud === true); setMailCloud(t.mail_cloud === true); setReminders(t.reminders ?? []); setDenied(t.ui_denied ?? []); } catch { /* the list stays as it was */ } }, [bridge]);
  useEffect(() => { void refresh(); void loadHosts(); void bridge.skills().then(setSkills, () => {}); }, [refresh, loadHosts, bridge]);
  const running = view?.run?.running === true;
  useEffect(() => {
    if (!running) return;
    const t = visibleInterval(() => void refresh(), pollMs);
    return () => clearInterval(t);
  }, [running, pollMs, refresh]);

  const chosen = role || view?.roles[0]?.name || "";
  const start = async () => {
    setProblem(""); setNote("");
    try { await bridge.startAgent(chosen, goal.trim()); setNote("Started. Anything that changes something will wait for you in Approvals."); await refresh(); }
    catch { setProblem("The core did not start the agent."); }
  };
  const stop = async () => { try { await bridge.stopAgent(); setNote("Stopping at the next step."); } catch { setProblem("The core did not answer."); } };

  const changeHost = async (h: string, on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setWebHost(h, on);
      if ("approval" in r) { setNote(`${r.summary} Waiting for your approval in Approvals.`); setHost(""); } else await loadHosts();
    } catch { setProblem("The core refused that host."); }
  };

  const changeScreen = async (on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setScreenCloud(on);
      if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else await loadHosts();
    } catch { setProblem("The core refused that."); }
  };

  const changeMemory = async (on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setMemoryCloud(on);
      if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else await loadHosts();
    } catch { setProblem("The core refused that."); }
  };

  const changeCalendar = async (on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setCalendarCloud(on);
      if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else await loadHosts();
    } catch { setProblem("The core refused that."); }
  };

  const changeMail = async (on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setMailCloud(on);
      if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else await loadHosts();
    } catch { setProblem("The core refused that."); }
  };

  const runSkill = async (s: SkillInfo) => {
    setProblem(""); setNote("");
    try { await bridge.runSkill(s.id, skillValues[s.id] ?? {}); setNote("Started. Anything that changes something will wait for you in Approvals."); await refresh(); }
    catch { setProblem("The core did not start that skill: check the fields."); }
  };

  const finishReminder = async (id: string) => {
    setProblem("");
    try { await bridge.reminderDone(id); await loadHosts(); } catch { setProblem("The core refused that."); }
  };

  const changeDenied = async (p: string, on: boolean) => {
    setProblem("");
    try {
      const r = await bridge.setUiDenied(p, on);
      if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else { setProgram(""); await loadHosts(); }
    } catch { setProblem("The core refused that program name."); }
  };

  const run = view?.run;
  return (
    <section id="sec-agent" className="panel" aria-label="Agent">
      <h2>Delegate to an agent</h2>
      <Live text={note} />
      {problem && <p role="alert" className="problem">{problem}</p>}
      <p className="note">Describe a goal and pick a role. The agent uses the cloud model, at most 12 steps and 5 minutes, only the tools of its role, and only inside the folders you allowed. Reading a folder's content is hidden from the model unless you switched that folder on in Files.</p>
      {view && !view.cloud && <p className="note">The cloud model is not set up: connect it in Cloud AI first.</p>}
      <label>Role
        <select value={chosen} onChange={(e) => setRole(e.target.value)} disabled={running}>
          {(view?.roles ?? []).map((r) => <option key={r.name} value={r.name}>{r.name}</option>)}
        </select>
      </label>
      <label>Goal <textarea value={goal} onChange={(e) => setGoal(e.target.value)} rows={3} maxLength={4000} disabled={running} /></label>
      {running
        ? <Button tone="danger" onClick={() => void stop()}>Stop</Button>
        : <Button tone="primary" onClick={() => void start()} disabled={!view?.cloud || !goal.trim() || !chosen}>Start</Button>}
      <div aria-label="Screen">
        <h3>Screen</h3>
        <p className="note">An agent can look at the text of your open windows (never password fields, password managers or JARVIS itself). What it reads is shown to you, and kept from the cloud model unless you switch this on.</p>
        <label className="check"><input type="checkbox" checked={screenCloud} aria-label="Screen text may be sent to the cloud model"
          onChange={(e) => void changeScreen(e.target.checked)} /> Screen text may be sent to the cloud model</label>
      </div>
      <div aria-label="Memory">
        <h3>Memory</h3>
        <p className="note">Some helpers can look things up in what you told JARVIS (never items marked sensitive). What they find is shown to you, and kept from the cloud model unless you switch this on.</p>
        <label className="check"><input type="checkbox" checked={memoryCloud} aria-label="Memory may be sent to the cloud model"
          onChange={(e) => void changeMemory(e.target.checked)} /> Memory may be sent to the cloud model</label>
      </div>
      <div aria-label="Skills">
        <h3>Skills</h3>
        <p className="note">Ready-made recipes. Each one uses only the few tools it needs, and anything that changes something still waits for your approval.</p>
        {skills.map((s) => (
          <div key={s.id} role="group" aria-label={`Skill ${s.title}`}>
            <strong>{s.title}</strong> <span className="note">{s.summary}</span>
            {s.params.map((p) => (
              <label key={p.name} className="field">{p.hint}
                <input type="text" aria-label={`${s.title}: ${p.name}`} value={skillValues[s.id]?.[p.name] ?? ""}
                  onChange={(e) => setSkillValues({ ...skillValues, [s.id]: { ...(skillValues[s.id] ?? {}), [p.name]: e.target.value } })} />
              </label>
            ))}
            <button type="button" aria-label={`Run skill ${s.title}`} onClick={() => void runSkill(s)}>Run</button>
          </div>
        ))}
      </div>
      <div aria-label="Reminders">
        <h3>Reminders</h3>
        <p className="note">Reminders a helper set for you after you approved the exact text. They stay on this PC.</p>
        {reminders.length === 0 ? <p className="note">No open reminders.</p> : (
          <ul>
            {reminders.map((r) => (
              <li key={r.id}>{new Date(r.due).toLocaleString()}: {r.text} <button type="button" aria-label={`Mark done: ${r.text}`} onClick={() => void finishReminder(r.id)}>Done</button></li>
            ))}
          </ul>
        )}
      </div>
      <div aria-label="Mail">
        <h3>Mail</h3>
        <p className="note">When Gmail is connected, a helper can search and read your mail and save a draft you approve. It can never send. Mail text is shown to you, and kept from the cloud model unless you switch this on; it can contain private things and text written by strangers.</p>
        <label className="check"><input type="checkbox" checked={mailCloud} aria-label="Mail may be sent to the cloud model"
          onChange={(e) => void changeMail(e.target.checked)} /> Mail may be sent to the cloud model</label>
      </div>
      <div aria-label="Calendar">
        <h3>Calendar</h3>
        <p className="note">When your Google Calendar is connected, a helper can read the titles and start times of your next events (never notes or guests). They are shown to you, and kept from the cloud model unless you switch this on.</p>
        <label className="check"><input type="checkbox" checked={calendarCloud} aria-label="Calendar events may be sent to the cloud model"
          onChange={(e) => void changeCalendar(e.target.checked)} /> Calendar events may be sent to the cloud model</label>
      </div>
      <div aria-label="Programs never looked at">
        <h3>Programs never looked at</h3>
        <p className="note">Besides the built-in list (password managers, security prompts, remote-control programs and JARVIS itself, which cannot be removed), an agent never looks at or acts on the programs you list here. Adding one takes effect at once; allowing one again asks you first.</p>
        <ul>
          {denied.map((d) => (
            <li key={d} className="row"><span className="mono">{d}</span><Button onClick={() => void changeDenied(d, false)} aria-label={`Allow ${d} again`}>Allow again</Button></li>
          ))}
        </ul>
        <div className="row">
          <label>Program to add (like notepad)<input value={program} onChange={(e) => setProgram(e.target.value)} autoComplete="off" spellCheck={false} /></label>
          <Button onClick={() => void changeDenied(program.trim(), true)} disabled={!program.trim()} aria-label="Never look at this program">Add</Button>
        </div>
      </div>
      <div aria-label="Web pages">
        <h3>Web pages</h3>
        <p className="note">An agent with web access asks you before it reads any page, showing the exact address. A host listed here is read without asking, but only until the agent has seen something from your files or a program: after that every page asks again.</p>
        <ul>
          {hosts.map((h) => (
            <li key={h} className="row"><span className="mono">{h}</span><Button onClick={() => void changeHost(h, false)} aria-label={`Remove ${h}`}>Remove</Button></li>
          ))}
        </ul>
        <div className="row">
          <label>Host to allow (like example.com)<input value={host} onChange={(e) => setHost(e.target.value)} autoComplete="off" spellCheck={false} /></label>
          <Button onClick={() => void changeHost(host.trim(), true)} disabled={!host.trim()}>Allow host</Button>
        </div>
      </div>
      {run && (
        <div aria-label="Run">
          <h3>{run.running ? "Working" : ENDINGS[run.ending ?? "failed"]}: <span className="mono">{run.role}</span></h3>
          <p>{run.goal}</p>
          <ol aria-label="Steps">
            {run.steps.map((s) => (
              <li key={s.n}>
                {s.by ? <span className="note">{s.by}: </span> : null}<span className="mono">{s.tool}</span> <span className="mono">{s.target}</span> — {s.outcome}
                {s.withheld ? <span className="note"> (kept from the cloud model)</span> : null}
                <details><summary>Result</summary><pre className="mono">{s.shown}</pre></details>
              </li>
            ))}
          </ol>
          {!run.running && run.reason && run.ending !== "done" && <p className="problem">{run.reason}</p>}
          {run.answer && <><h3>Answer</h3><pre className="mono">{run.answer}</pre></>}
        </div>
      )}
    </section>
  );
}
