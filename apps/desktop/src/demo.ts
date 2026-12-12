import type { CoreBridge, Frame, Host, Snapshot } from "./core/types";

/** Development only (`pnpm run dev`, address ending in `#demo`): a core that answers from memory, with
 *  knobs on `window.demo` for looking at the avatar and measuring it. It is not part of the release
 *  build: `main.tsx` imports it behind `import.meta.env.DEV`, so the bundler drops it. */
export function demoBridge(): CoreBridge {
  const host: Host = { level: "NORMAL", pressure: "Normal", thermal: "Nominal", swap_used_mib: 0 };
  let tasks: Snapshot["tasks"] = [];
  let cursor = 1;
  const projects: import("./core/types").ProjectView[] = [];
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
    listProjects: async () => projects.map((p) => ({ id: p.id, name: p.name, updated_at: 0, tasks: p.tasks.length, artifacts: p.artifacts.length })),
    openProject: async (id) => { const p = projects.find((x) => x.id === id); if (!p) throw new Error("no such project"); return structuredClone(p); },
    createProject: async (name) => {
      const id = `p${projects.length + 1}`;
      projects.push({ id, name, conversations: [{ id: `c${id}`, title: name, messages: [] }], artifacts: [{ id: "a1", name: "plan.md", media_type: "text/markdown", size: 412, at: 0 }],
        tasks: [{ task_id: "t1", title: "Index the notes folder", state: "RUNNING", percent: 60, progress: [{ percent: 60, note: "12 of 20 files read", at: 0 }] }] });
      return id;
    },
    addMessage: async (project, _c, role, format, body) => {
      const p = projects.find((x) => x.id === project); const c = p?.conversations[0]; if (!c) return;
      c.messages.push({ id: `m${c.messages.length}`, role, format, body, at: 0 });
      if (role === "user") c.messages.push({ id: `m${c.messages.length}`, role: "assistant", format: "markdown", body: "Here is a **short plan**: start with the notes folder, then review what is left.", at: 0 });
    },
    speech: async () => ({ voice: null, rate: 175 }),
    voices: async () => [],
    setSpeech: async (c) => ({ voice: c.voice ?? null, rate: c.rate ?? 175 }),
    previewVoice: async () => {},
    polish: async (text) => ({ text, changes: [] }),
    say: async (project, _c, text) => {
      const p = projects.find((x) => x.id === project); const c = p?.conversations[0]; if (!c) return;
      c.messages.push({ id: `m${c.messages.length}`, role: "user", format: "text", body: text, at: 0 });
      c.messages.push({ id: `m${c.messages.length}`, role: "assistant", format: "markdown", body: "Here is a **short plan**: start with the notes folder, then review what is left.", at: 0 });
    },
    openLink: async () => {},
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
    knowledge: async () => ({ enabled: true, folders: ["/Users/you/Notes"], chunks: 42 }),
    searchKnowledge: async (q) => [{ chunk_id: "c1", path: "/Users/you/Notes/plan.md", text: `Match for "${q}": the review is led by Marta.`, score: 0.8, untrusted: true }],
    syncKnowledge: async () => ({ added: 0, changed: 1, removed: 0, unchanged: 5, skipped: 0 }),
    tools: async () => ({ enabled: true, folders: ["/Users/you/Work"], tools: [
      { id: "fs.list", version: "1.0.0", risk: "R0", effects: "read", status: "implemented" },
      { id: "shell.run", version: "1.0.0", risk: "R3", effects: "write", status: "planned" } ] }),
    toolAudit: async () => [{ at: 0, actor: "owner", tool: "fs.list", target: "/Users/you/Work", outcome: "allowed", code: "OK" }],
    fsList: async (path) => path.endsWith("docs") ? { entries: ["notes.txt"], dirs: [] } : { entries: ["docs", "readme.txt"], dirs: ["docs"] },
    fsRead: async () => ({ text: "Demo file.\nNothing here is real.", offset: 0, size: 31, eof: true }),
    fsSearch: async (_p, _m, q) => ({ matches: [{ path: "readme.txt", line: 1, snippet: `Match for "${q}"` }], truncated: false }),
    requestFileChange: async (r) => ({ approval: "demo", summary: `Demo: ${r.op} (nothing is changed in the preview)` }),
    requestFolder: async (p) => ({ approval: "demo", summary: `Demo: allow ${p} (nothing is changed in the preview)` }),
    requestCommand: async (r) => ({ approval: "demo", summary: `Demo: run ${r.program} (nothing is started in the preview)` }),
    commandResult: async () => ({ state: "done", status: 0, stdout: "Demo output.", stderr: "", ms: 12 }),
    reminderDone: async () => {},
    dot: async () => [{ id: "dot-demo1", at: Date.now(), kind: "note" as const, title: "Nothing needs you right now", body: "This is where Dot will leave what it noticed.", sources: [], proposal: null }],
    dotDismiss: async () => {},
    dotName: async () => "Dot",
    dotRename: async (n: string) => n,
    analytics: async () => { const p = { requests: 0, input_tokens: 0, output_tokens: 0, by_model: [], by_agent: [], claude: [], mixed_cost_micros: 0 }; return { currency: "USD" as const, prices_as_of: "2026-11-03", note: "", prices: [], today: p, month: p, all: p, budget_micros: 0, projection: { basis_days: 1, month_input_tokens: 0, month_output_tokens: 0, month_micros_mixed: 0, mixed_budget_pct: null, claude: [] } }; },
    setAnalyticsBudget: async (usd: number) => Math.round(usd * 1_000_000),
    dotAutonomy: async () => false,
    dotSetAutonomy: async (on: boolean) => on,
    dotAct: async () => {},
    setMailCloud: async (on) => on ? { approval: "demo", summary: "Demo: nothing is shared in the preview" } : { mail_cloud: false as const },
    setCalendarCloud: async (on) => on ? { approval: "demo", summary: "Demo: nothing is shared in the preview" } : { calendar_cloud: false as const },
    setMemoryCloud: async (on) => on ? { approval: "demo", summary: "Demo: nothing is shared in the preview" } : { memory_cloud: false as const },
    setScreenCloud: async (on) => on ? { approval: "demo", summary: "Demo: nothing is read in the preview" } : { screen_cloud: false as const },
    setUiDenied: async (_p, on) => on ? { ui_denied: [] as string[] } : { approval: "demo", summary: "Demo: nothing is read in the preview" },
    setWebHost: async (_h, on) => on ? { approval: "demo", summary: "Demo: nothing is read in the preview" } : { web: false as const },
    setFolderCloud: async (_p, on) => on ? { approval: "demo", summary: "Demo: nothing is sent in the preview" } : { cloud: false as const },
    agent: async () => ({ cloud: true, roles: [{ name: "programmer", tools: ["fs.list", "fs.read"] }, { name: "researcher", tools: ["fs.list", "fs.read", "fs.search"] }], run: { running: false, role: "researcher", goal: "Find the budget notes", steps: [{ n: 1, tool: "fs.search", target: "/Users/you/Work", outcome: "ok", withheld: false, shown: "readme.txt" }], ending: "done" as const, reason: "done", answer: "Demo answer: nothing was run in the preview." } }),
    startAgent: async () => {},
    skills: async () => [{ id: "summarise-folder", version: 1, title: "Summarise a folder", summary: "Reads what is in a folder and tells you what it holds.", role: "researcher", tools: ["fs.list", "fs.read", "fs.search"], params: [{ name: "folder", hint: "Full path of the folder" }] }],
    runSkill: async () => {},
    stopAgent: async () => {},
    removeFolder: async () => ({ enabled: true, folders: ["/Users/you/Work"], owner_folders: [], tools: [] }),
    credentials: async () => ({ keychain: true, reason: null, slots: [
      { id: "provider:nvidia-nim", label: "NVIDIA NIM", group: "ai", saved: false, used_by: "Cloud answers", note: "The conversation, never memory or files, is sent" },
      { id: "connector:github", label: "GitHub", group: "apps", saved: true, used_by: "Reading your repositories (nothing can be changed)", note: "A personal access token with the narrowest scope you need" } ] }),
    saveCredential: async () => {},
    clearCredential: async () => {},
    githubCheck: async () => ({ connected: true, login: "demo-user" }),
    githubRepos: async () => [{ name: "demo-user/jarvis", private: true, updated_at: "2026-12-01T00:00:00Z", open_issues: 2 }],
    google: async () => ({ attached: true, client: true, services: [{ service: "gmail", connected: false, state: null }, { service: "calendar", connected: true, state: "connected" }] }),
    googleBegin: async () => {}, googleDisconnect: async () => {},
    googleGmail: async () => ({ unread: 2, messages: [{ from: "Ada <ada@example.org>", subject: "Demo message" }] }),
    googleCalendar: async () => ({ events: [{ title: "Demo meeting", start: "2026-12-06T10:00:00+01:00" }] }),
    workflows: async () => ({ enabled: true, runs: [] }),
    devices: async () => ({ pairing: "approval", reason: "a new device is added only after you approve it in Approvals", devices: [{ id: "dev-0123456789abcdef", name: "Phone", state: "approved", capabilities: ["notify"], expires_at: 4102444800000 }] }),
    requestDevice: async () => {}, requestAgent: async () => {}, revokeDevice: async () => {}, retireAgent: async () => {}, resolveReconciliation: async () => {},
    agents: async () => ({ creation: "approval", reason: "an agent is created only after you approve it in Approvals", live: [], profiles: [
      { name: "generalist", tools: [{ id: "fs.list", status: "implemented" }, { id: "web.research", status: "planned" }], scopes: ["fs.read"] } ] }),
    deleteLearning: async () => ({ scopes: [], collecting: false, reason: "nothing is collected", outcomes: { count: 0, since: null, newest: null, keep_days: 90, limit: 10000 }, consents: [], datasets: [], strategies: [], evals: [] }),
    setLearningConsent: async () => ({ scopes: [], collecting: false, reason: "nothing is collected", outcomes: { count: 0, since: null, newest: null, keep_days: 90, limit: 10000 }, consents: [], datasets: [], strategies: [], evals: [] }),
    learning: async () => ({ scopes: [{ scope: "outcomes", label: "Learn from the outcome of tasks (what worked and what failed)", granted: false }], collecting: false, reason: "nothing is collected: allow a source above to start", outcomes: { count: 0, since: null, newest: null, keep_days: 90, limit: 10000 }, consents: [], datasets: [], strategies: [], evals: [] }),
    ai: async () => ({ configured: false, ready: false, provider: "nvidia-nim", prompt_only: true, blockers: ["demo"], credits: [] }),
    updateCheck: async () => ({ current: "0.2.5", latest: "0.2.6", available: true, page: "release page" }),
    updateOpen: async () => {},
    voice: async () => ({ wake: false, sensitivity: 5 }),
    setWake: async (on: boolean) => (on ? { wake: false, approval: "demo" } : { wake: false }),
    models: async () => ({ voice_ready: false, recognition_ready: false, models: [{ id: "piper-engine", kind: "engine" as const, title: "Piper voice engine", note: "demo", bytes: 19000000, state: "absent" as const, percent: 0, error: "" }] }),
    requestModel: async () => {},
    realtime: async () => ({ on: false, has_place: false, lat: null, lon: null, label: "", tz_min: 0 }),
    setRealtime: async (p) => ({ on: !!p.on, has_place: true, lat: p.lat ?? null, lon: p.lon ?? null, label: p.label ?? "", tz_min: p.tz_min ?? 0 }),
    storage: async () => ({ items: [{ id: "downloads", title: "Unfinished downloads", note: "demo", bytes: 0 }], data_bytes: 1000000 }),
    storageClear: async (id) => ({ id, freed: 0 }),
    removeModel: async () => ({ voice_ready: false, recognition_ready: false, models: [] }),
    aiTest: async () => ({ ok: true, model: "demo", sample: "ready", latency_ms: 420 }),
    setAiQuota: async () => ({ configured: false, ready: false, provider: "nvidia-nim", prompt_only: true, blockers: ["demo"], credits: [] }),
    subscribe: (_c, onFrame, signal) => new Promise<void>((res) => {
      listeners.add(onFrame);
      signal.addEventListener("abort", () => { listeners.delete(onFrame); res(); });
    }),
  };
}
