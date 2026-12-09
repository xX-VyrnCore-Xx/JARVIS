import { useCallback, useEffect, useState } from "react";
import type { ControlBridge, FileRequest, FsMatch, ToolsStatus } from "../core/types";
import { Button } from "../ui/Button";
import { Live } from "../ui/Live";

/** The separator a folder uses: `\` for a Windows path, `/` otherwise. */
const sepOf = (p: string) => (p.includes("\\") && !p.includes("/") ? "\\" : "/");
const join = (base: string, name: string) => `${base}${sepOf(base)}${name}`;
const baseName = (p: string) => p.split(/[\\/]/).pop() ?? p;
const parentOf = (p: string) => { const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\")); return i > 0 ? p.slice(0, i) : p; };

/** Browse the folders the owner allowed and ask for changes. Everything shown comes from files and is
 *  plain text: it is never turned into elements. A change is only a request; it waits in Approvals. */
export function Files({ bridge }: { bridge: ControlBridge }) {
  const [tools, setTools] = useState<ToolsStatus | null>(null);
  const [dir, setDir] = useState<string | null>(null);
  const [listing, setListing] = useState<{ entries: string[]; dirs: string[] } | null>(null);
  const [file, setFile] = useState<{ path: string; text: string; eof: boolean } | null>(null);
  const [draft, setDraft] = useState("");
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState("");
  const [matches, setMatches] = useState<FsMatch[] | null>(null);
  const [text, setText] = useState({ folder: "", name: "", content: "", dirName: "", moveTo: "", query: "", mode: "name" as "name" | "text" });
  const set = (k: keyof typeof text, v: string) => setText((t) => ({ ...t, [k]: v }));

  const reload = useCallback(async () => { try { setTools(await bridge.tools()); } catch { setProblem("The core did not answer."); } }, [bridge]);
  useEffect(() => { void reload(); }, [reload]);

  const attempt = async (f: () => Promise<void>) => {
    setProblem("");
    try { await f(); } catch { setProblem("The core refused that."); }
  };
  const open = (path: string) => attempt(async () => {
    const l = await bridge.fsList(path);
    setDir(path); setListing({ entries: l.entries, dirs: l.dirs ?? [] }); setFile(null); setMatches(null);
  });
  const openFile = (path: string) => attempt(async () => {
    const r = await bridge.fsRead(path);
    setFile({ path, text: r.text, eof: r.eof }); setDraft(r.text);
  });
  const ask = (req: FileRequest) => attempt(async () => {
    const r = await bridge.requestFileChange(req);
    setNote(`${r.summary} Waiting for your approval in Approvals.`);
  });
  const search = () => attempt(async () => {
    if (!dir || !text.query.trim()) return;
    setMatches((await bridge.fsSearch(dir, text.mode, text.query.trim())).matches);
  });

  const folders = tools?.enabled ? tools.folders : [];
  const owned = new Set(tools?.owner_folders ?? []);
  const cloud = new Set(tools?.cloud_folders ?? []);
  return (
    <section id="sec-files" className="panel" aria-label="Files">
      <h2>Files</h2>
      <Live text={note} />
      {problem && <p role="alert" className="problem">{problem}</p>}
      <p className="note">The box next to a folder decides whether what an agent reads there (file text, command output) may be sent to the cloud model. It is off until you approve it, and you can switch it off at any time.</p>
      <p className="note">JARVIS can read and search only inside the folders you allow. Creating, replacing, moving and deleting always wait for your approval, and passwords, keys and similar files stay locked.</p>

      <h3>Allowed folders</h3>
      {folders.length === 0
        ? <p>No folder is allowed yet.</p>
        : (
          <ul aria-label="Allowed folders" className="slots">
            {folders.map((f) => (
              <li key={f} className="row">
                <span className="mono">{f}</span>
                <Button onClick={() => void open(f)} aria-label={`Open ${f}`}>Browse</Button>
                <label className="check"><input type="checkbox" checked={cloud.has(f)} aria-label={`Send results from ${f} to the cloud model`}
                  onChange={(e) => void attempt(async () => {
                    const r = await bridge.setFolderCloud(f, e.target.checked);
                    if ("approval" in r) setNote(`${r.summary} Waiting for your approval in Approvals.`); else await reload();
                  })} /> Cloud model may see results</label>
                {owned.has(f)
                  ? <Button onClick={() => void attempt(async () => setTools(await bridge.removeFolder(f)))} aria-label={`Remove ${f}`}>Remove</Button>
                  : <span className="note">set in the configuration</span>}
              </li>
            ))}
          </ul>
        )}
      <div className="row">
        <label>Folder to allow (full path)<input value={text.folder} onChange={(e) => set("folder", e.target.value)} autoComplete="off" spellCheck={false} /></label>
        <Button tone="primary" disabled={!text.folder.trim()} onClick={() => void attempt(async () => {
          const r = await bridge.requestFolder(text.folder.trim());
          setNote(`${r.summary} Waiting for your approval in Approvals.`); set("folder", "");
        })}>Ask to allow</Button>
      </div>

      {dir && listing && (
        <>
          <h3>In <span className="mono">{dir}</span></h3>
          {folders.includes(dir) ? null : <Button onClick={() => void open(parentOf(dir))} aria-label="Open the folder above">Up</Button>}
          <ul aria-label="Contents">
            {listing.entries.length === 0 && <li className="note">Empty.</li>}
            {listing.entries.map((n) => listing.dirs.includes(n)
              ? <li key={n}><Button onClick={() => void open(join(dir, n))} aria-label={`Open folder ${n}`}>{n}/</Button></li>
              : <li key={n}><Button onClick={() => void openFile(join(dir, n))} aria-label={`Open file ${n}`}>{n}</Button></li>)}
          </ul>
          <div className="row">
            <label>Search by
              <select value={text.mode} onChange={(e) => set("mode", e.target.value)}><option value="name">file name</option><option value="text">text inside</option></select>
            </label>
            <label>Search for<input value={text.query} onChange={(e) => set("query", e.target.value)} autoComplete="off" /></label>
            <Button onClick={() => void search()}>Search</Button>
          </div>
          {matches && (matches.length === 0 ? <p>Nothing found.</p> : (
            <ul aria-label="Search results">
              {matches.map((m, i) => <li key={`${m.path}-${i}`}><Button onClick={() => void openFile(join(dir, m.path))} aria-label={`Open file ${m.path}`}>{m.path}{m.line ? `:${m.line}` : ""}</Button>{m.snippet && <span className="note"> {m.snippet}</span>}</li>)}
            </ul>
          ))}

          <h3>New</h3>
          <div className="row">
            <label>New file name<input value={text.name} onChange={(e) => set("name", e.target.value)} autoComplete="off" /></label>
            <label>New file content<textarea rows={2} value={text.content} onChange={(e) => set("content", e.target.value)} /></label>
            <Button disabled={!text.name.trim()} onClick={() => void ask({ op: "create", path: join(dir, text.name.trim()), content: text.content })}>Ask to create the file</Button>
          </div>
          <div className="row">
            <label>New folder name<input value={text.dirName} onChange={(e) => set("dirName", e.target.value)} autoComplete="off" /></label>
            <Button disabled={!text.dirName.trim()} onClick={() => void ask({ op: "mkdir", path: join(dir, text.dirName.trim()) })}>Ask to create the folder</Button>
          </div>
        </>
      )}

      {file && (
        <div role="region" aria-label={`File ${baseName(file.path)}`}>
          <h3>{baseName(file.path)}</h3>
          <pre className="mono" aria-label={`Content of ${baseName(file.path)}`}>{file.text}</pre>
          {!file.eof && <p className="note">Only the first part is shown, so it cannot be replaced from here.</p>}
          {file.eof && (
            <div className="row">
              <label>Edit content<textarea rows={4} value={draft} onChange={(e) => setDraft(e.target.value)} /></label>
              <Button onClick={() => void ask({ op: "write", path: file.path, content: draft })}>Ask to replace the content</Button>
            </div>
          )}
          <div className="row">
            <label>Move to (full path)<input value={text.moveTo} onChange={(e) => set("moveTo", e.target.value)} autoComplete="off" /></label>
            <Button disabled={!text.moveTo.trim()} onClick={() => void ask({ op: "move", path: file.path, to: text.moveTo.trim() })}>Ask to move</Button>
            <Button onClick={() => void ask({ op: "delete", path: file.path })}>Ask to move to the Recycle Bin</Button>
          </div>
        </div>
      )}
    </section>
  );
}
