import { useCallback, useEffect, useState } from "react";
import type { CommandResult, ControlBridge, ToolsStatus } from "../core/types";
import { Button } from "../ui/Button";
import { Live } from "../ui/Live";

/** Ask JARVIS to run a program. This only asks: the exact command waits in Approvals, runs with no
 *  network inside one folder you allowed, and its output comes back here as plain text (never turned
 *  into elements, never an instruction). */
export function Commands({ bridge }: { bridge: ControlBridge }) {
  const [tools, setTools] = useState<ToolsStatus | null>(null);
  const [f, setF] = useState({ program: "", args: "", cwd: "", timeout: "30", write: false });
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState("");
  const [asked, setAsked] = useState<string | null>(null);
  const [result, setResult] = useState<CommandResult | null>(null);

  const reload = useCallback(async () => { try { setTools(await bridge.tools()); } catch { setProblem("The core did not answer."); } }, [bridge]);
  useEffect(() => { void reload(); }, [reload]);

  const folders = tools?.enabled ? tools.folders : [];
  const set = <K extends keyof typeof f>(k: K, v: (typeof f)[K]) => setF((x) => ({ ...x, [k]: v }));
  const cwd = f.cwd || folders[0] || "";

  const ask = async () => {
    setProblem(""); setResult(null); setAsked(null);
    const args = f.args.split("\n").filter((l) => l.length > 0);
    try {
      const r = await bridge.requestCommand({ program: f.program.trim(), args, cwd, timeout_s: Number(f.timeout) || 30, write: f.write });
      setAsked(r.approval);
      setNote(`${r.summary} Waiting for your approval in Approvals.`);
    } catch { setProblem("The core refused that command."); }
  };
  const show = async () => {
    if (!asked) return;
    setProblem("");
    try { setResult(await bridge.commandResult(asked)); } catch { setProblem("There is no result yet: approve the command in Approvals first."); }
  };

  return (
    <section id="sec-commands" className="panel" aria-label="Commands">
      <h2>Commands</h2>
      <Live text={note} />
      {problem && <p role="alert" className="problem">{problem}</p>}
      <p className="note">Nothing runs until you approve the exact command. It runs with no network and can read only the working folder (and write there only if you tick the box). Dangerous commands are refused outright.</p>
      {folders.length === 0
        ? <p className="note">No folder is allowed yet: allow one in Files first.</p>
        : <>
            <label>Program <input value={f.program} onChange={(e) => set("program", e.target.value)} maxLength={260} placeholder="cmd, powershell, or a full path" /></label>
            <label>Arguments (one per line) <textarea value={f.args} onChange={(e) => set("args", e.target.value)} rows={4} maxLength={900} /></label>
            <label>Working folder
              <select value={cwd} onChange={(e) => set("cwd", e.target.value)}>
                {folders.map((d) => <option key={d} value={d}>{d}</option>)}
              </select>
            </label>
            <label>Stop after (seconds, 1 to 120) <input inputMode="numeric" value={f.timeout} onChange={(e) => set("timeout", e.target.value)} maxLength={3} /></label>
            <label className="check"><input type="checkbox" checked={f.write} onChange={(e) => set("write", e.target.checked)} /> May change files in the working folder</label>
            <Button onClick={() => void ask()} disabled={!f.program.trim()}>Ask to run</Button>
          </>}
      {asked && <Button onClick={() => void show()}>Show the result</Button>}
      {result && (
        <div aria-label="Result">
          {result.state === "failed"
            ? <p className="problem">It did not run: {result.error}</p>
            : <p>{result.timed_out ? "Stopped at the time limit." : `Finished with code ${result.status ?? "?"}`} in {result.ms} ms.</p>}
          {result.stdout ? <><h3>Output</h3><pre className="mono">{result.stdout}</pre></> : null}
          {result.stderr ? <><h3>Errors</h3><pre className="mono">{result.stderr}</pre></> : null}
        </div>
      )}
    </section>
  );
}
