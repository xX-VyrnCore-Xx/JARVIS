import { CursorRefused, type AiStatus, type ArtifactContent, type CoreBridge, type DotNote, type AiAnalytics, type EventRow, type Frame, type Host, type MemoryItem, type PolicyView, type Message, type ProjectSummary, type ProjectView, type SkillInfo, type Snapshot } from "../core/types";

export const task = (id: string, state: string, origin = "owner") => ({ id, state, priority: "interactive", origin, deadline: 0 });
export const snapshot = (over: Partial<Snapshot> = {}): Snapshot => ({
  cursor: 0, state: "READY", proactive_enabled: false,
  health: { worker_pid: 1, restarts: 0, inflight: 0, quarantined: false },
  tasks: [], approvals: [], incidents: [], reconciliations: [], ...over,
});
export const ev = (gseq: number, kind: string, aggregate = "t1"): EventRow => ({ gseq, aggregate, seq: 1, kind, payload: "", at: 0 });
export const approval = (id = "a1", over = {}) => ({
  id, tool: "tool.delete", target: "/data/old.txt", risk: "R3", summary: "Run tool.delete on the target shown",
  actor: "worker", action_hash: "h".repeat(64), expires_at: Date.now() + 600_000, params: {}, task_id: "t1", ...over,
});

type Script = (cursor: number, push: (f: Frame) => void, signal: AbortSignal) => Promise<void>;

/** A core that answers from scripts and records what the UI asked. */
export class FakeCore implements CoreBridge {
  projects: ProjectView[] = [];
  artifacts: Record<string, ArtifactContent> = {};
  sent: { project: string; conversation: string | null; role: string; format: string; body: string }[] = [];
  paused: string[] = [];
  resumed: string[] = [];
  opened: string[] = [];
  async listProjects(): Promise<ProjectSummary[]> {
    return this.projects.map((p) => ({ id: p.id, name: p.name, updated_at: 0, tasks: p.tasks.length, artifacts: p.artifacts.length }));
  }
  async openProject(id: string): Promise<ProjectView> {
    this.opened.push(id);
    const p = this.projects.find((x) => x.id === id);
    if (!p) throw new Error("unknown project");
    return structuredClone(p);
  }
  async createProject(name: string) {
    const id = `p${this.projects.length + 1}`;
    this.projects.push({ id, name, conversations: [], artifacts: [], tasks: [] });
    return id;
  }
  async addMessage(project: string, conversation: string | null, role: Message["role"], format: Message["format"], body: string) {
    this.sent.push({ project, conversation, role, format, body });
    const p = this.projects.find((x) => x.id === project)!;
    if (!p.conversations.length) p.conversations.push({ id: "c1", title: "Conversation 1", messages: [] });
    p.conversations[0].messages.push({ id: `m${this.sent.length}`, role, format, body, at: 0 });
  }
  said: { project: string; conversation: string | null; text: string }[] = [];
  spoken: boolean[] = [];
  sayError = "";
  linksOpened: string[] = [];
  async openLink(url: string) { this.linksOpened.push(url); }
  async polish(text: string) {
    const fixed = text.replace(/\bperche\b/g, "perché");
    return { text: fixed, changes: fixed === text ? [] : [{ from: "perche", to: "perché" }] };
  }
  async say(project: string, conversation: string | null, text: string, speak = false) {
    this.said.push({ project, conversation, text });
    this.spoken.push(speak);
    if (this.sayError) throw this.sayError;
    const p = this.projects.find((x) => x.id === project)!;
    let c = conversation ? p.conversations.find((x) => x.id === conversation) : undefined;
    if (!c) {
      c = { id: `c${p.conversations.length + 1}`, title: `Conversation ${p.conversations.length + 1}`, messages: [] };
      p.conversations.push(c);
    }
    c.messages.push({ id: `u${this.said.length}`, role: "user", format: "text", body: text, at: 0 });
    c.messages.push({ id: `a${this.said.length}`, role: "assistant", format: "markdown", body: "Here is the answer.", at: 0 });
  }
  async getArtifact(id: string) { return this.artifacts[id]; }
  async pauseTask(id: string) { this.paused.push(id); }
  async resumeTask(id: string) { this.resumed.push(id); }
  hostNow: Host = { level: "NORMAL", pressure: "Normal", thermal: "Nominal", swap_used_mib: 0 };
  async host() { return this.hostNow; }
  snapshots: Snapshot[] = [snapshot()];
  streams: Script[] = [];
  subscribedFrom: number[] = [];
  snapshotCalls = 0;
  decided: [string, boolean][] = [];
  cancelled: string[] = [];
  async snapshot() { this.snapshotCalls++; return this.snapshots[Math.min(this.snapshotCalls - 1, this.snapshots.length - 1)]; }
  async subscribe(cursor: number, onFrame: (f: Frame) => void, signal: AbortSignal) {
    this.subscribedFrom.push(cursor);
    const s = this.streams.shift();
    if (!s) return new Promise<void>((res) => signal.addEventListener("abort", () => res()));
    // Like the real bridge: aborting ends the stream.
    await Promise.race([s(cursor, onFrame, signal), new Promise<void>((res) => { if (signal.aborted) res(); else signal.addEventListener("abort", () => res()); })]);
  }
  async decideApproval(id: string, grant: boolean) { this.decided.push([id, grant]); }
  async cancelTask(id: string) { this.cancelled.push(id); }
  memories: MemoryItem[] = [];
  forgotten: string[] = [];
  policyNow: PolicyView = { ceilings: [], safe_mode: false };
  stops: string[] = [];
  resumed2 = 0;
  async memory(query?: string) { const q = (query ?? "").toLowerCase(); return this.memories.filter((m) => !q || m.text.toLowerCase().includes(q)); }
  async forgetMemory(id: string) { this.forgotten.push(id); this.memories = this.memories.filter((m) => m.id !== id); }
  async policy() { return structuredClone(this.policyNow); }
  async setPolicy(layer: string, subject: string, level: string) {
    this.policyNow.ceilings = [...this.policyNow.ceilings.filter((c) => !(c.layer === layer && c.subject === subject)), { layer, subject, level }];
    return structuredClone(this.policyNow);
  }
  async emergencyStop(reason: string) { this.stops.push(reason); this.policyNow.safe_mode = true; }
  async resume() { this.resumed2++; this.policyNow.safe_mode = false; }
  updateNow = { current: "0.2.5", latest: "0.2.5", available: false, page: "https://github.com/x/y/releases/latest" };
  updateOpened = 0;
  storageNow = { items: [
    { id: "downloads", title: "Unfinished downloads", note: "Pieces that did not finish.", bytes: 2_500_000 },
    { id: "old_versions", title: "Old versions of files", note: "Copies kept for 30 days.", bytes: 0 },
    { id: "run_results", title: "Results of commands", note: "Output of approved commands.", bytes: 4_000 },
  ], data_bytes: 9_000_000 };
  realtimeNow: import("../core/types").RealtimeView = { on: false, has_place: false, lat: null, lon: null, label: "", tz_min: 0 };
  async realtime() { return structuredClone(this.realtimeNow); }
  async setRealtime(p: { on?: boolean; lat?: number; lon?: number; label?: string; tz_min?: number; clear?: boolean }) {
    const r = this.realtimeNow;
    if (p.clear) { Object.assign(r, { on: false, has_place: false, lat: null, lon: null, label: "" }); return structuredClone(r); }
    if (p.lat !== undefined && p.lon !== undefined) { r.lat = Math.round(p.lat * 10) / 10; r.lon = Math.round(p.lon * 10) / 10; r.has_place = true; }
    if (p.label !== undefined) r.label = p.label;
    if (p.on !== undefined) { if (p.on && !r.has_place) throw new Error("a place is needed"); r.on = p.on; }
    return structuredClone(r);
  }
  storageCleared: string[] = [];
  async storage() { return structuredClone(this.storageNow); }
  async storageClear(id: string) {
    this.storageCleared.push(id);
    const it = this.storageNow.items.find((i) => i.id === id)!; const freed = it.bytes; it.bytes = 0;
    return { id, freed };
  }
  signedNow: { configured: boolean; available: boolean; current: string; latest?: string; notes?: string } | null = null;
  installed = 0;
  async signedUpdate() { if (!this.signedNow) throw new Error("no shell"); return this.signedNow; }
  async installUpdate() { this.installed += 1; }
  async updateCheck() { return this.updateNow; }
  async updateOpen() { this.updateOpened += 1; }
  wakeNow = { wake: false, sensitivity: 5 };
  speechNow: { voice: string | null; rate: number } = { voice: null, rate: 175 };
  previews = 0;
  async speech() { return this.speechNow; }
  async voices() { return [{ name: "Alice", lang: "it_IT" }, { name: "Samantha", lang: "en_US" }]; }
  async setSpeech(change: { voice?: string; rate?: number }) {
    this.speechNow = { voice: change.voice === undefined ? this.speechNow.voice : change.voice || null, rate: change.rate ?? this.speechNow.rate };
    return this.speechNow;
  }
  async previewVoice() { this.previews += 1; }
  async voice() { return this.wakeNow; }
  async setWake(on: boolean) { this.woke.push(on); if (!on) this.wakeNow = { ...this.wakeNow, wake: false }; return on ? { wake: false, approval: "ap-wake" } : this.wakeNow; }
  woke: boolean[] = [];
  aiNow: AiStatus = { configured: false, ready: false, provider: "nvidia-nim", prompt_only: true, blockers: ["cloud AI is off: set ai.cloud_enabled and ai.free_credits_only, enable nvidia-nim with a model"], credits: [] };
  quotaCalls: [string, number, number][] = [];
  knowledgeNow: import("../core/types").KnowledgeStatus = { enabled: false, reason: "knowledge is off: set knowledge.roots to the folders JARVIS may read", folders: [], chunks: 0 };
  passages: import("../core/types").KnowledgePassage[] = [];
  knowledgeQueries: string[] = [];
  syncs = 0;
  toolsNow: import("../core/types").ToolsStatus = { enabled: false, reason: "tools are off: set tools.roots to the folders tools may touch", folders: [], tools: [] };
  audit: import("../core/types").ToolAuditRow[] = [];
  async knowledge() { return structuredClone(this.knowledgeNow); }
  async searchKnowledge(q: string) { this.knowledgeQueries.push(q); return structuredClone(this.passages); }
  async syncKnowledge() { this.syncs += 1; this.knowledgeNow.chunks = 2; return { added: 1, changed: 0, removed: 0, unchanged: 0, skipped: 0 }; }
  async tools() { return structuredClone(this.toolsNow); }
  /** A tiny file system for the files page: absolute path -> content for files; folders listed apart. */
  files: Record<string, string> = {};
  folders: string[] = [];
  fsCalls: string[] = [];
  fileRequests: import("../core/types").FileRequest[] = [];
  folderRequests: string[] = [];
  folderRemovals: string[] = [];
  private children(path: string) {
    const sep = path.includes("\\") ? "\\" : "/";
    const under = (p: string) => p.startsWith(path + sep) && !p.slice(path.length + 1).includes(sep);
    const dirs = this.folders.filter(under).map((p) => p.slice(path.length + 1));
    const files = Object.keys(this.files).filter(under).map((p) => p.slice(path.length + 1));
    return { dirs, files };
  }
  async fsList(path: string) { this.fsCalls.push(`list ${path}`); const { dirs, files } = this.children(path); return { entries: [...dirs, ...files].sort(), dirs }; }
  async fsRead(path: string) {
    this.fsCalls.push(`read ${path}`);
    const t = this.files[path];
    if (t === undefined) throw new Error("not a file");
    return { text: t, offset: 0, size: t.length, eof: true };
  }
  async fsSearch(path: string, mode: "name" | "text", query: string) {
    this.fsCalls.push(`search ${mode} ${query} in ${path}`);
    const q = query.toLowerCase();
    const matches = Object.entries(this.files).filter(([p, t]) => p.startsWith(path) && (mode === "name" ? p.toLowerCase().includes(q) : t.toLowerCase().includes(q)))
      .map(([p]) => ({ path: p.slice(path.length + 1), line: mode === "name" ? 0 : 1, snippet: "" }));
    return { matches, truncated: false };
  }
  async requestFileChange(req: import("../core/types").FileRequest) { this.fileRequests.push(req); return { approval: "ap-1", summary: `Asked: ${req.op} ${req.path}` }; }
  async requestFolder(path: string) { this.folderRequests.push(path); return { approval: "ap-2", summary: `Allow JARVIS to read and search files inside "${path}".` }; }
  commandRequests: import("../core/types").CommandRequest[] = [];
  commandOutput: import("../core/types").CommandResult | null = null;
  async requestCommand(req: import("../core/types").CommandRequest) { this.commandRequests.push(req); return { approval: "ap-3", summary: `Run ${req.program} ${req.args.map((a) => `[${a}]`).join(" ")} in ${req.cwd}. Network off.` }; }
  async commandResult(_approval: string): Promise<import("../core/types").CommandResult> { if (!this.commandOutput) throw new Error("no result"); return structuredClone(this.commandOutput); }
  cloudCalls: [string, boolean][] = [];
  agentNow: import("../core/types").AgentView = { cloud: true, roles: [{ name: "programmer", tools: ["fs.list", "fs.read", "shell.run"] }, { name: "researcher", tools: ["fs.list", "fs.read"] }], run: null };
  agentCalls: string[] = [];
  screenCalls: boolean[] = [];
  async setScreenCloud(on: boolean) {
    this.screenCalls.push(on);
    if (!on) { this.toolsNow = { ...this.toolsNow, screen_cloud: false }; return { screen_cloud: false as const }; }
    return { approval: "ap-6", summary: "Allow screen text to be sent to the cloud model." };
  }
  dotNow: DotNote[] = [];
  dismissCalls: string[] = [];
  async dot() { return structuredClone(this.dotNow); }
  actCalls: string[] = [];
  dotNameNow = "Dot";
  async dotName() { return this.dotNameNow; }
  analyticsNow: AiAnalytics | null = null;
  budgetUsdNow = 0;
  async analytics() { return this.analyticsNow ?? sampleAnalytics(); }
  async setAnalyticsBudget(usd: number) { this.budgetUsdNow = usd; return Math.round(usd * 1_000_000); }
  autonomyNow = false;
  async dotAutonomy() { return this.autonomyNow; }
  async dotSetAutonomy(on: boolean) { this.autonomyNow = on; return on; }
  async dotRename(name: string) { this.dotNameNow = name.trim(); return this.dotNameNow; }
  async dotAct(id: string) { this.actCalls.push(id); this.dotNow = this.dotNow.map((n) => (n.id === id ? { ...n, proposal: null } : n)); }
  async dotDismiss(id: string) { this.dismissCalls.push(id); this.dotNow = this.dotNow.filter((n) => n.id !== id); }
  doneCalls: string[] = [];
  async reminderDone(id: string) {
    this.doneCalls.push(id);
    this.toolsNow = { ...this.toolsNow, reminders: (this.toolsNow.reminders ?? []).filter((r) => r.id !== id) };
  }
  mailCalls: boolean[] = [];
  async setMailCloud(on: boolean) {
    this.mailCalls.push(on);
    if (!on) { this.toolsNow = { ...this.toolsNow, mail_cloud: false }; return { mail_cloud: false as const }; }
    return { approval: "ap-9", summary: "Allow mail text to be sent to the cloud model." };
  }
  calendarCalls: boolean[] = [];
  async setCalendarCloud(on: boolean) {
    this.calendarCalls.push(on);
    if (!on) { this.toolsNow = { ...this.toolsNow, calendar_cloud: false }; return { calendar_cloud: false as const }; }
    return { approval: "ap-8", summary: "Allow calendar events to be sent to the cloud model." };
  }
  memoryCalls: boolean[] = [];
  async setMemoryCloud(on: boolean) {
    this.memoryCalls.push(on);
    if (!on) { this.toolsNow = { ...this.toolsNow, memory_cloud: false }; return { memory_cloud: false as const }; }
    return { approval: "ap-7", summary: "Allow memory to be sent to the cloud model." };
  }
  denyCalls: [string, boolean][] = [];
  async setUiDenied(program: string, on: boolean) {
    this.denyCalls.push([program, on]);
    if (on) {
      const next = [...new Set([...(this.toolsNow.ui_denied ?? []), program])].sort();
      this.toolsNow = { ...this.toolsNow, ui_denied: next };
      return { ui_denied: next };
    }
    return { approval: "ap-7", summary: `Allow an agent to look at "${program}" again.` };
  }
  webCalls: [string, boolean][] = [];
  async setWebHost(host: string, on: boolean) {
    this.webCalls.push([host, on]);
    if (!on) { this.toolsNow = { ...this.toolsNow, web_hosts: (this.toolsNow.web_hosts ?? []).filter((h) => h !== host) }; return { web: false as const }; }
    return { approval: "ap-5", summary: `Allow reading pages from "${host}" without asking.` };
  }
  async setFolderCloud(path: string, on: boolean) {
    this.cloudCalls.push([path, on]);
    if (!on) { this.toolsNow = { ...this.toolsNow, cloud_folders: (this.toolsNow.cloud_folders ?? []).filter((f) => f !== path) }; return { cloud: false as const }; }
    return { approval: "ap-4", summary: `Allow results from "${path}" to be sent to the cloud model.` };
  }
  async agent() { return structuredClone(this.agentNow); }
  skillsNow: SkillInfo[] = [{ id: "summarise-folder", version: 1, title: "Summarise a folder", summary: "Reads what is in a folder.", role: "researcher", tools: ["fs.list"], params: [{ name: "folder", hint: "Full path of the folder" }] }];
  skillCalls: [string, Record<string, string>][] = [];
  async skills() { return structuredClone(this.skillsNow); }
  async runSkill(id: string, params: Record<string, string>) { this.skillCalls.push([id, params]); }
  async startAgent(role: string, goal: string) { this.agentCalls.push(`start ${role}: ${goal}`); }
  async stopAgent() { this.agentCalls.push("stop"); }
  async removeFolder(path: string) { this.folderRemovals.push(path); this.toolsNow = { ...this.toolsNow, folders: this.toolsNow.folders.filter((f) => f !== path), owner_folders: (this.toolsNow.owner_folders ?? []).filter((f) => f !== path) }; return structuredClone(this.toolsNow); }
  async toolAudit() { return structuredClone(this.audit); }
  credentialsNow: import("../core/types").CredentialsView = { keychain: true, reason: null, slots: [
    { id: "provider:nvidia-nim", label: "NVIDIA NIM", group: "ai", saved: false, used_by: "Cloud answers", note: "The conversation, never memory or files, is sent" },
    { id: "connector:github", label: "GitHub", group: "apps", saved: false, used_by: "Reading your repositories", note: "A personal access token" },
    { id: "connector:slack", label: "Slack", group: "apps", saved: false, used_by: null, note: "A bot token" } ] };
  keyCalls: [string, string][] = [];
  workflowsNow: import("../core/types").WorkflowsView = { enabled: false, runs: [] };
  agentsNow: import("../core/types").AgentsView = { creation: "approval", reason: "an agent is created only after you approve it in Approvals", profiles: [], live: [] };
  learningNow: import("../core/types").LearningView = { scopes: [{ scope: "outcomes", label: "Learn from the outcome of tasks", granted: false }, { scope: "demonstration:general", label: "Learn from watching you", granted: false }], collecting: false, reason: "nothing is collected", outcomes: { count: 0, since: null, newest: null, keep_days: 90, limit: 10000 }, consents: [], datasets: [], strategies: [], evals: [] };
  async credentials() { return structuredClone(this.credentialsNow); }
  async saveCredential(id: string, value: string) { this.keyCalls.push([id, value]); this.credentialsNow.slots = this.credentialsNow.slots.map((s) => s.id === id ? { ...s, saved: true } : s); }
  async clearCredential(id: string) { this.keyCalls.push([id, ""]); this.credentialsNow.slots = this.credentialsNow.slots.map((s) => s.id === id ? { ...s, saved: false } : s); }
  githubCalls: string[] = [];
  githubFails = false;
  githubReposNow: import("../core/types").GithubRepo[] = [];
  async githubCheck() { this.githubCalls.push("check"); if (this.githubFails) throw new Error("PERMISSION_DENIED"); return { connected: true, login: "octo" }; }
  async githubRepos() { this.githubCalls.push("repos"); if (this.githubFails) throw new Error("PERMISSION_DENIED"); return structuredClone(this.githubReposNow); }
  async workflows() { return structuredClone(this.workflowsNow); }
  devicesNow: import("../core/types").DevicesView = { pairing: "approval", reason: "a new device is added only after you approve it in Approvals", devices: [] };
  googleNow: import("../core/types").GoogleView = { attached: true, client: true, services: [{ service: "gmail", connected: false, state: null }, { service: "calendar", connected: false, state: null }] };
  async google() { return structuredClone(this.googleNow); }
  async googleBegin(s: string) { this.requests.push(`google-begin:${s}`); }
  async googleDisconnect(s: string) { this.requests.push(`google-disconnect:${s}`); }
  async googleGmail() { this.requests.push("gmail"); return { unread: 3, messages: [{ from: "Ann <b>x</b>", subject: "Hello" }] }; }
  async googleCalendar() { this.requests.push("calendar"); return { events: [{ title: "Dentist", start: "2026-12-06T10:00:00+01:00" }] }; }
  requests: string[] = [];
  async requestDevice(name: string, key: string, caps: string[], days: number) { this.requests.push(`device:${name}:${key}:${caps.join("+")}:${days}`); }
  async requestAgent(profile: string, hours: number) { this.requests.push(`agent:${profile}:${hours}`); }
  async revokeDevice(id: string) { this.requests.push(`revoke:${id}`); }
  async resolveReconciliation(id: string, how: string) { this.requests.push(`reconcile:${id}:${how}`); }
  async retireAgent(id: string) { this.requests.push(`retire:${id}`); }
  async devices() { return structuredClone(this.devicesNow); }
  async agents() { return structuredClone(this.agentsNow); }
  consentCalls: [string, boolean][] = [];
  async setLearningConsent(scope: string, granted: boolean) {
    this.consentCalls.push([scope, granted]);
    this.learningNow.scopes = this.learningNow.scopes.map((s) => s.scope === scope ? { ...s, granted } : s);
    return structuredClone(this.learningNow);
  }
  deleteCalls = 0;
  async deleteLearning() { this.deleteCalls += 1; this.learningNow.outcomes.count = 0; return structuredClone(this.learningNow); }
  async learning() { return structuredClone(this.learningNow); }
  modelsNow: import("../core/types").ModelsView = { voice_ready: false, recognition_ready: false, models: [
    { id: "whisper-tiny-q5_1", kind: "recognizer", title: "Offline speech recognition: Whisper.cpp multilingual tiny (Q5_1)", note: "Italian and other languages.", bytes: 32152673, state: "absent", percent: 0, error: "" },
    { id: "piper-engine", kind: "engine", title: "Piper voice engine", note: "The program.", bytes: 19146957, state: "absent", percent: 0, error: "" },
    { id: "voice-it-paola", kind: "voice", title: "Italian voice: Paola", note: "A voice.", bytes: 63228098, state: "installed", percent: 100, error: "" },
    { id: "voice-en-alan", kind: "voice", title: "English voice: Alan", note: "A voice.", bytes: 63228235, state: "downloading", percent: 40, error: "" },
  ] };
  modelRequests: string[] = [];
  modelRemovals: string[] = [];
  async models() { return structuredClone(this.modelsNow); }
  async requestModel(id: string) { this.modelRequests.push(id); }
  async removeModel(id: string) { this.modelRemovals.push(id); this.modelsNow.models = this.modelsNow.models.map((m) => m.id === id ? { ...m, state: "absent" as const, percent: 0 } : m); return structuredClone(this.modelsNow); }
  aiTestError = "";
  aiTestFailed: { model: string; reason: string }[] = [];
  aiTestCalls = 0;
  async aiTest() { this.aiTestCalls += 1; if (this.aiTestError) throw new Error(this.aiTestError); return { ok: true, model: "m/x", sample: "ready", latency_ms: 321, failed: this.aiTestFailed }; }
  async ai() { return structuredClone(this.aiNow); }
  async setAiQuota(window: "day" | "month", maxRequests: number, maxTokens: number) {
    this.quotaCalls.push([window, maxRequests, maxTokens]);
    this.aiNow.credits = [...this.aiNow.credits.filter((c) => c.window !== window), { window, requests: 0, max_requests: maxRequests, tokens: 0, max_tokens: maxTokens }];
    this.aiNow.blockers = this.aiNow.blockers.filter((b) => !b.startsWith("no free quota"));
    this.aiNow.ready = this.aiNow.blockers.length === 0;
    return structuredClone(this.aiNow);
  }
  captionList: { seq: number; text: string }[] = [];
  captionCalls: number[] = [];
  async captions(after: number) {
    this.captionCalls.push(after);
    return { last: this.captionList.at(-1)?.seq ?? 0, captions: this.captionList.filter((c) => c.seq > after) };
  }
}
export { CursorRefused };
export const until = async (f: () => boolean, ms = 2000) => {
  const t = Date.now();
  while (!f()) { if (Date.now() - t > ms) throw new Error("timeout"); await new Promise((r) => setTimeout(r, 5)); }
};

const period = (req: number, inp: number, out: number): AiAnalytics["today"] => ({
  requests: req, input_tokens: inp, output_tokens: out,
  by_model: req ? [{ provider: "nvidia-nim", model: "nvidia/nemotron", tier: "general", requests: req, input_tokens: inp, output_tokens: out }] : [],
  by_agent: req ? [{ agent: "conversation", requests: req, input_tokens: inp, output_tokens: out }] : [],
  claude: [
    { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", cost_micros: Math.ceil(inp * 2 + out * 10) },
    { id: "claude-haiku-5-5", name: "Claude Haiku 5.5", cost_micros: Math.ceil(inp * 0.1 + out * 0.5) },
  ],
  mixed_cost_micros: Math.ceil(inp * 2 + out * 10),
});
export const sampleAnalytics = (): AiAnalytics => ({
  currency: "USD", prices_as_of: "2026-11-03", note: "List prices per million tokens; no caching, batch or long-prompt tiers. An estimate, not an invoice.",
  prices: [{ id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", input_micros_per_mtok: 2_000_000, output_micros_per_mtok: 10_000_000 }],
  today: period(3, 1_000_000, 500_000), month: period(30, 10_000_000, 5_000_000), all: period(30, 10_000_000, 5_000_000),
  budget_micros: 0,
  projection: { basis_days: 2, month_input_tokens: 150_000_000, month_output_tokens: 75_000_000, month_micros_mixed: 1_050_000_000, mixed_budget_pct: null,
    claude: [{ id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", cost_micros: 1_050_000_000, budget_pct: null }] },
});
