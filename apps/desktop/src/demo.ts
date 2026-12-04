import type { CoreBridge, Frame, Host, Snapshot } from "./core/types";

/** Development only (`pnpm run dev`, address ending in `#demo`): a core that answers from memory, with
 *  knobs on `window.demo` for looking at the avatar and measuring it. It is not part of the release
 *  build: `main.tsx` imports it behind `import.meta.env.DEV`, so the bundler drops it. */
export function demoBridge(): CoreBridge {
  const host: Host = { level: "NORMAL", pressure: "Normal", thermal: "Nominal", swap_used_mib: 0 };
  let tasks: Snapshot["tasks"] = [];
  let cursor = 1;
  const listeners = new Set<(f: Frame) => void>();
  const snap = (): Snapshot => ({
    cursor, state: "READY", proactive_enabled: false, host,
    health: { worker_pid: 1, restarts: 0, inflight: tasks.length, quarantined: false },
    tasks, approvals: [], incidents: [], reconciliations: [],
  });
  (window as unknown as { demo: unknown }).demo = {
    host: (o: Partial<Host>) => Object.assign(host, o),
    work: (on: boolean) => {
      tasks = on ? [{ id: "demo-task-0001", state: "RUNNING", priority: "interactive", origin: "owner", deadline: 0 }] : [];
      cursor += 1;
      listeners.forEach((l) => l({ cursor, events: [{ gseq: cursor, aggregate: "demo-task-0001", seq: 1, kind: on ? "task.queued" : "task.done", payload: "", at: 0 }] }));
    },
  };
  return {
    snapshot: async () => snap(),
    host: async () => ({ ...host }),
    listProjects: async () => [],
    openProject: async () => { throw new Error("no projects in the demo"); },
    createProject: async () => "p",
    addMessage: async () => {},
    getArtifact: async () => ({ name: "x", media_type: "text/plain", text: "" }),
    pauseTask: async () => {},
    resumeTask: async () => {},
    decideApproval: async () => {},
    cancelTask: async () => {},
    captions: async (after) => ({ last: after, captions: [] }),
    memory: async () => [],
    forgetMemory: async () => {},
    policy: async () => ({ ceilings: [], safe_mode: false }),
    setPolicy: async () => ({ ceilings: [], safe_mode: false }),
    emergencyStop: async () => {},
    resume: async () => {},
    ai: async () => ({ configured: false, ready: false, provider: "nvidia-nim", prompt_only: true, blockers: ["demo"], credits: [] }),
    setAiQuota: async () => ({ configured: false, ready: false, provider: "nvidia-nim", prompt_only: true, blockers: ["demo"], credits: [] }),
    subscribe: (_c, onFrame, signal) => new Promise<void>((res) => {
      listeners.add(onFrame);
      signal.addEventListener("abort", () => { listeners.delete(onFrame); res(); });
    }),
  };
}
