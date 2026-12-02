import { CursorRefused, type CoreBridge, type Frame, type Host, type Snapshot } from "./types";

/** The only way the UI reaches the core: Tauri commands of the desktop shell, which talk to the local
 *  socket. The webview itself has no network access (see the content security policy). */
type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

declare global { interface Window { __TAURI_INTERNALS__?: { invoke: Invoke }; } }

export function tauriBridge(): CoreBridge {
  const invoke: Invoke = (c, a) => {
    const t = window.__TAURI_INTERNALS__;
    return t ? t.invoke(c, a) : Promise.reject(new Error("not running inside the desktop shell"));
  };
  const call = async (method: string, payload = "", key = ""): Promise<string> =>
    (await invoke("core_call", { method, key, payload })) as string;
  return {
    async host() { return JSON.parse(await call("get.host")) as Host; },
    async snapshot() { return JSON.parse(await call("get.snapshot")) as Snapshot; },
    async decideApproval(id, grant) { await call("approval.decide", `${grant ? "grant" : "deny"} ${id}`, crypto.randomUUID()); },
    async cancelTask(id) { await call("task.cancel", id, crypto.randomUUID()); },
    async subscribe(cursor, onFrame, signal) {
      const stream = (await invoke("core_stream_open", { cursor })) as string;
      const stop = () => { void invoke("core_stream_close", { stream }).catch(() => {}); };
      if (signal.aborted) { stop(); return; }
      signal.addEventListener("abort", stop);
      try {
        for (;;) {
          const m = JSON.parse((await invoke("core_stream_next", { stream })) as string) as
            { frame?: Frame; end?: boolean; error?: string; refused?: boolean };
          if (signal.aborted || m.end) return;
          if (m.error) throw m.refused ? new CursorRefused(m.error) : new Error(m.error);
          if (m.frame) onFrame(m.frame);
        }
      } finally { signal.removeEventListener("abort", stop); }
    },
  };
}
