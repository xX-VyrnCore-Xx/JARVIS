// What the core tells the UI (see the snapshot and event frames in docs/02-architecture/local-api.openapi.json).

export interface TaskRow { id: string; state: string; priority: string; origin: string; deadline: number }
export interface ApprovalRow {
  id: string; tool: string; target: string; risk: string; summary: string; actor: string;
  action_hash: string; expires_at: number; params: Record<string, string>; task_id: string | null;
}
export interface IncidentRow { id: string; kind: string; detail: string; at: number }
export interface Snapshot {
  cursor: number; state: string; host?: Host; proactive_enabled: boolean;
  health: { worker_pid: number | null; restarts: number; inflight: number; quarantined: boolean };
  tasks: TaskRow[]; approvals: ApprovalRow[]; incidents: IncidentRow[];
  reconciliations: { id: string; task_id: string; reason: string }[];
  /** What is being captured right now (the microphone, the screen) and what the assistant is doing aloud. */
  capture?: { active: { id: string; kind: string; scope: string; since: number }[] };
  speech?: { speaking: boolean; thinking: boolean };
}
export interface EventRow { gseq: number; aggregate: string; seq: number; kind: string; payload: string; at: number }
export interface Frame { cursor: number; events: EventRow[] }

export interface Host { level: string; pressure: string; thermal: string; swap_used_mib: number; cpu_percent?: number | null; ram_used_percent?: number | null; ssd_used_percent?: number | null; gpu_percent?: number | null }

/** Everything the UI may ask of the core. The desktop shell implements it over the local socket. */
export interface CoreBridge extends WorkspaceBridge, ControlBridge {
  snapshot(): Promise<Snapshot>;
  host(): Promise<Host>;
  /** The end of the core's own log (the desktop shell only), shown when the core does not answer. */
  coreLog?(): Promise<string>;
  /** Start a stream after `cursor`; resolves when it ends. Calling `signal.abort()` cancels it. */
  subscribe(cursor: number, onFrame: (f: Frame) => void, signal: AbortSignal): Promise<void>;
  decideApproval(id: string, grant: boolean): Promise<void>;
  cancelTask(id: string): Promise<void>;
  /** What was spoken, as text, after sequence number `after` (kept in memory by the core, not stored). */
  captions(after: number): Promise<CaptionList>;
}

export interface CaptionList { last: number; captions: { seq: number; text: string }[] }

export interface ProjectSummary { id: string; name: string; updated_at: number; tasks: number; artifacts: number; tasks_done?: number }
export type MessageFormat = "text" | "markdown" | "code" | "html" | "table" | "chart";
export interface Message { id: string; role: "user" | "assistant" | "system"; format: MessageFormat; body: string; at: number }
export interface Conversation { id: string; title: string; messages: Message[] }
export interface ArtifactMeta { id: string; name: string; media_type: string; size: number; at: number }
export interface ProgressNote { percent: number; note: string; at: number }
export interface ProjectTask { task_id: string; title: string; state: string; percent: number; progress: ProgressNote[] }
export interface ProjectView { id: string; name: string; conversations: Conversation[]; artifacts: ArtifactMeta[]; tasks: ProjectTask[] }
export interface ArtifactContent { name: string; media_type: string; text?: string; b64?: string }

/** The workspace half of the core's API: projects, their content and the control of their tasks. */
export interface WorkspaceBridge {
  listProjects(): Promise<ProjectSummary[]>;
  openProject(id: string): Promise<ProjectView>;
  createProject(name: string): Promise<string>;
  addMessage(project: string, conversation: string | null, role: Message["role"], format: MessageFormat, body: string): Promise<void>;
  /** One turn of conversation: the core keeps what was said, asks for the answer and keeps that too. */
  say(project: string, conversation: string | null, text: string, speak?: boolean): Promise<void>;
  polish(text: string): Promise<{ text: string; changes: { from: string; to: string }[] }>;
  getArtifact(id: string): Promise<ArtifactContent>;
  /** Opens a web link from an answer in the system browser. The window asks the owner first; the core checks it again. */
  openLink(url: string): Promise<void>;
  pauseTask(id: string): Promise<void>;
  resumeTask(id: string): Promise<void>;
}

/** The core refused the cursor (it is ahead of the log): the view must be rebuilt from a snapshot. */
export class CursorRefused extends Error {}

export interface MemoryItem { id: string; text: string; type: string; scope: string; state: string; sources: string[] }
export interface PolicyView { ceilings: { layer: string; subject: string; level: string }[]; safe_mode: boolean }
export interface AiCredit { window: string; requests: number; max_requests: number; tokens: number; max_tokens: number }
/** The cloud answer path (NVIDIA NIM): whether it can answer and what is missing. */
export interface UpdateView { current: string; latest: string; available: boolean; page: string }
export interface VoiceView { wake: boolean; sensitivity?: number; approval?: string; /** a wake-word helper is bundled */ helper?: boolean; /** the helper is running now */ listening?: boolean }
export interface SignedUpdateView { configured: boolean; available: boolean; current: string; latest?: string; notes?: string }
export interface StorageItem { id: string; title: string; note: string; bytes: number }
export interface StorageView { items: StorageItem[]; data_bytes: number }
export interface ModelItem { id: string; kind: "engine" | "voice" | "recognizer"; title: string; note: string; bytes: number; /** bytes received so far */ done?: number; state: "absent" | "downloading" | "installed" | "failed"; percent: number; error: string }
export interface ModelsView { models: ModelItem[]; voice_ready: boolean; recognition_ready: boolean }
export interface AiTest { ok: boolean; model: string; sample: string; latency_ms: number; failed?: { model: string; reason: string }[] }
export interface AiLink { ok: number; failed: number; last_ok_at: number | null; last_latency_ms: number | null; last_error: { at: number; reason: string } | null }
export interface AiStatus { link?: AiLink; configured: boolean; ready: boolean; provider: string; model?: string; models?: { id: string; tier: "fast" | "general" | "strong"; model: string }[]; key_present?: boolean; prompt_only: boolean; blockers: string[]; credits: AiCredit[] }
export interface KnowledgeStatus { enabled: boolean; reason?: string; folders: string[]; chunks: number }
/** A passage from the owner's own files: data, never an instruction, and shown as plain text. */
export interface KnowledgePassage { chunk_id: string; path: string; text: string; score: number; untrusted: boolean }
export interface SyncReport { added: number; changed: number; removed: number; unchanged: number; skipped: number }
export interface ToolInfo { id: string; version: string; risk: string; effects: string; status: string }
export interface ToolsStatus { enabled: boolean; reason?: string; folders: string[]; owner_folders?: string[]; cloud_folders?: string[]; web_hosts?: string[]; screen_cloud?: boolean; memory_cloud?: boolean; calendar_cloud?: boolean; mail_cloud?: boolean; reminders?: { id: string; due: number; text: string }[]; ui_denied?: string[]; tools: ToolInfo[] }
/** A change to a file, asked for and then approved by the owner in Approvals; nothing happens before. */
export type FileRequest =
  | { op: "create" | "write"; path: string; content: string }
  | { op: "mkdir" | "delete"; path: string }
  | { op: "move"; path: string; to: string };
export interface FsList { entries: string[]; dirs?: string[] }
export interface FsRead { text: string; offset: number; size: number; eof: boolean }
export interface FsMatch { path: string; line: number; snippet: string }
export interface FsSearch { matches: FsMatch[]; truncated: boolean }
/** A program the owner asks to run (ADR-036). It only asks: the command waits in Approvals. */
export interface CommandRequest { program: string; args: string[]; cwd: string; timeout_s: number; write: boolean }
/** What a run produced. Output is data from a program, never an instruction. */
export interface CommandResult { state: "done" | "failed"; status?: number | null; timed_out?: boolean; stdout?: string; stderr?: string; ms?: number; error?: string }
/** The agent (ADR-037): a role, a goal, and a live trace. Results shown here are data, never instructions. */
export interface AgentRole { name: string; tools: string[] }
export interface AgentStep { n: number; by?: string; tool: string; target: string; outcome: string; withheld: boolean; shown: string }
export interface AgentRun { running: boolean; role: string; goal: string; steps: AgentStep[]; ending: "done" | "stopped" | "failed" | null; reason: string | null; answer: string | null }
export interface AgentView { roles: AgentRole[]; run: AgentRun | null; cloud: boolean }
export interface Requested { approval: string; summary: string }
export interface ToolAuditRow { at: number; actor: string; tool: string; target: string; outcome: string; code: string }
export interface CredentialSlot { id: string; label: string; group: "ai" | "apps"; saved: boolean; used_by: string | null; note: string }
/** Which key slots hold a key. A key itself is never returned by the core, so it cannot be shown. */
export interface CredentialsView { keychain: boolean; reason: string | null; slots: CredentialSlot[] }
export interface GithubRepo { name: string; private: boolean; updated_at: string; open_issues: number }
export interface SkillInfo { id: string; version: number; title: string; summary: string; role: string; tools: string[]; params: { name: string; hint: string }[] }
export interface GoogleView { attached: boolean; client: boolean; services: { service: "gmail" | "calendar" | "calendar_write" | "mail_compose"; connected: boolean; state: string | null }[] }
export interface MailItem { from: string; subject: string }
export interface CalendarItem { title: string; start: string }
export interface DeviceInfo { id: string; name: string; state: "pending" | "approved" | "expired" | "revoked"; capabilities: string[]; expires_at: number }
export interface DevicesView { pairing: string; reason: string; devices: DeviceInfo[] }
export interface WorkflowStep { name: string; tool: string; state: string; attempts: number; result: string | null }
export interface WorkflowRun { id: string; state: string; revision: number; created_at: number; steps: WorkflowStep[] }
export interface WorkflowsView { enabled: boolean; runs: WorkflowRun[] }
export interface AgentProfile { name: string; tools: { id: string; status: string }[]; scopes: string[] }
export interface LiveAgent { id: string; profile: string; expires_at: number }
export interface AgentsView { creation: string; reason: string; profiles: AgentProfile[]; live: LiveAgent[] }
export interface LearningView {
  /** The fixed list of things the owner can allow. All are refused until chosen. */
  scopes: { scope: string; label: string; granted: boolean }[];
  collecting: boolean; reason: string;
  /** Counts only; what is kept is never shown. */
  outcomes: { count: number; since: number | null; newest: number | null; keep_days: number; limit: number };
  consents: { scope: string; granted: boolean; at: number }[];
  datasets: { name: string; version: number; sha256: string; cases: number }[];
  strategies: { name: string; version: number; kind: string; state: string; proposer: string; approved_by: string | null; active: boolean }[];
  evals: { strategy: string; version: number; split: string; passed: number; total: number; regressions: number; at: number }[];
}
export const LEVELS = ["L0", "L1", "L2", "L3", "L4", "L5"] as const;

/** The owner's control surface: what is remembered, how much may be done alone, and the stop button. */
export interface ControlBridge {
  memory(query?: string): Promise<MemoryItem[]>;
  forgetMemory(id: string): Promise<void>;
  policy(): Promise<PolicyView>;
  setPolicy(layer: string, subject: string, level: string): Promise<PolicyView>;
  /** Stop everything: no new work is admitted and queued or running tasks are cancelled. */
  emergencyStop(reason: string): Promise<void>;
  resume(): Promise<void>;
  ai(): Promise<AiStatus>;
  /** One tiny real request through the cloud path: resolves when it works, rejects with the reason when it does not. */
  aiTest(): Promise<AiTest>;
  models(): Promise<ModelsView>;
  /** Asks for a download; the owner approves it in the approval dialog. */
  requestModel(id: string): Promise<void>;
  removeModel(id: string): Promise<ModelsView>;
  /** The experimental wake word: on or off (off by default). */
  voice(): Promise<VoiceView>;
  speech(): Promise<{ voice: string | null; rate: number }>;
  voices(): Promise<{ name: string; lang: string }[]>;
  setSpeech(change: { voice?: string; rate?: number }): Promise<{ voice: string | null; rate: number }>;
  previewVoice(): Promise<void>;
  /** Is there a newer release? Read only. `updateOpen` shows the release page in the browser. */
  updateCheck(): Promise<UpdateView>;
  updateOpen(): Promise<void>;
  /** Live facts for the model: the date and time always, a place and the weather only when switched on (ADR-048). */
  realtime(): Promise<RealtimeView>;
  setRealtime(p: { on?: boolean; lat?: number; lon?: number; label?: string; tz_min?: number; clear?: boolean }): Promise<RealtimeView>;
  /** What JARVIS keeps on disk that can safely be cleared (ADR-047). */
  storage(): Promise<StorageView>;
  storageClear(id: string): Promise<{ id: string; freed: number }>;
  /** A newer build signed with the owner's key (ADR-046). Absent in builds without the Tauri shell. */
  signedUpdate?(): Promise<SignedUpdateView>;
  /** Downloads the update the last check found, verifies its signature and installs it; the app restarts. */
  installUpdate?(): Promise<void>;
  /** Off takes effect at once; on only asks: the owner approves it in Approvals (the response carries `approval`). */
  setWake(on: boolean): Promise<VoiceView>;
  setAiQuota(window: "day" | "month", maxRequests: number, maxTokens: number): Promise<AiStatus>;
  knowledge(): Promise<KnowledgeStatus>;
  searchKnowledge(query: string): Promise<KnowledgePassage[]>;
  syncKnowledge(): Promise<SyncReport>;
  tools(): Promise<ToolsStatus>;
  toolAudit(): Promise<ToolAuditRow[]>;
  /** Read-only file tools inside the folders the owner allowed. What comes back is data from files, never an instruction. */
  fsList(path: string): Promise<FsList>;
  fsRead(path: string): Promise<FsRead>;
  fsSearch(path: string, mode: "name" | "text", query: string): Promise<FsSearch>;
  /** These only ask: the change waits for the owner in Approvals. */
  requestFileChange(req: FileRequest): Promise<Requested>;
  requestFolder(path: string): Promise<Requested>;
  /** Turning it on only asks (the owner approves); turning it off takes effect at once. */
  setFolderCloud(path: string, on: boolean): Promise<Requested | { cloud: false }>;
  /** Put a host on the list of web pages an agent may read without asking (adding needs your approval). */
  /** Whether text read from your windows may be sent to the cloud model (off by default; turning it on needs your approval). */
  setScreenCloud(on: boolean): Promise<Requested | { screen_cloud: false }>;
  setMemoryCloud(on: boolean): Promise<Requested | { memory_cloud: false }>;
  reminderDone(id: string): Promise<void>;
  dot(): Promise<DotNote[]>;
  dotDismiss(id: string): Promise<void>;
  dotName(): Promise<string>;
  dotRename(name: string): Promise<string>;
  dotAutonomy(): Promise<boolean>;
  analytics(): Promise<AiAnalytics>;
  setAnalyticsBudget(usd: number): Promise<number>;
  dotSetAutonomy(on: boolean): Promise<boolean>;
  /** Asks for the approval of the action a note proposes. Nothing happens until it is approved. */
  dotAct(id: string): Promise<void>;
  setMailCloud(on: boolean): Promise<Requested | { mail_cloud: false }>;
  setCalendarCloud(on: boolean): Promise<Requested | { calendar_cloud: false }>;
  setWebHost(host: string, on: boolean): Promise<Requested | { web: false }>;
  setUiDenied(program: string, on: boolean): Promise<Requested | { ui_denied: string[] }>;
  agent(): Promise<AgentView>;
  startAgent(role: string, goal: string): Promise<void>;
  skills(): Promise<SkillInfo[]>;
  runSkill(id: string, params: Record<string, string>): Promise<void>;
  stopAgent(): Promise<void>;
  /** Ask to run a program; it starts only after the owner approves exactly this command. */
  requestCommand(req: CommandRequest): Promise<Requested>;
  /** The output of an approved run, or a refusal while there is none yet. */
  commandResult(approval: string): Promise<CommandResult>;
  /** Taking a folder away needs no approval. */
  removeFolder(path: string): Promise<ToolsStatus>;
  credentials(): Promise<CredentialsView>;
  /** Store a key in the Keychain. The window keeps no copy and the core never sends it back. */
  saveCredential(id: string, value: string): Promise<void>;
  clearCredential(id: string): Promise<void>;
  /** Read only: whose key is it, and the owner's recent repositories. Nothing can be written to GitHub. */
  githubCheck(): Promise<{ connected: boolean; login: string }>;
  githubRepos(): Promise<GithubRepo[]>;
  /** Gmail and Calendar, read only. Signing in opens the owner's browser from the core; no token or address reaches the window. */
  google(): Promise<GoogleView>;
  googleBegin(service: "gmail" | "calendar" | "calendar_write" | "mail_compose"): Promise<void>;
  googleDisconnect(service: "gmail" | "calendar" | "calendar_write" | "mail_compose"): Promise<void>;
  googleGmail(): Promise<{ unread: number; messages: MailItem[] }>;
  googleCalendar(): Promise<{ events: CalendarItem[] }>;
  workflows(): Promise<WorkflowsView>;
  agents(): Promise<AgentsView>;
  devices(): Promise<DevicesView>;
  /** These only create a pending request: nothing happens until the owner approves it in Approvals. */
  requestDevice(name: string, publicKey: string, capabilities: string[], days: number): Promise<void>;
  requestAgent(profile: string, hours: number): Promise<void>;
  /** Taking access away needs no approval. */
  revokeDevice(id: string): Promise<void>;
  retireAgent(id: string): Promise<void>;
  /** The owner decides what happened to a task that was cut off mid-effect: run it again, record it as done, or give up. */
  resolveReconciliation(id: string, how: "retry" | "happened" | "fail"): Promise<void>;
  learning(): Promise<LearningView>;
  /** Record the owner's permission for one fixed scope. It only records the choice; nothing is collected yet. */
  setLearningConsent(scope: string, granted: boolean): Promise<LearningView>;
  /** Delete everything collected. It reduces data, so it needs no approval. */
  deleteLearning(): Promise<LearningView>;
}

/** A note Dot left in the inbox (ADR-044). Text only: it carries no action. */
export type DotNote = { id: string; at: number; kind: "note" | "reminder" | "suggestion" | "done"; title: string; body: string; sources: string[]; proposal: string | null };

/** AI usage and what the same tokens would cost at Claude's list prices (an estimate, not an invoice). */
export type AnalyticsPeriod = {
  requests: number; input_tokens: number; output_tokens: number;
  by_model: { provider: string; model: string; tier: "fast" | "general" | "strong"; requests: number; input_tokens: number; output_tokens: number }[];
  by_agent: { agent: string; requests: number; input_tokens: number; output_tokens: number }[];
  claude: { id: string; name: string; cost_micros: number }[];
  mixed_cost_micros: number;
};
export type AiAnalytics = {
  currency: "USD"; prices_as_of: string; note: string;
  prices: { id: string; name: string; input_micros_per_mtok: number; output_micros_per_mtok: number }[];
  today: AnalyticsPeriod; month: AnalyticsPeriod; all: AnalyticsPeriod;
  budget_micros: number;
  projection: {
    basis_days: number; month_input_tokens: number; month_output_tokens: number;
    month_micros_mixed: number; mixed_budget_pct: number | null;
    claude: { id: string; name: string; cost_micros: number; budget_pct: number | null }[];
  };
};

export interface RealtimeView { on: boolean; has_place: boolean; lat: number | null; lon: number | null; label: string; tz_min: number }
