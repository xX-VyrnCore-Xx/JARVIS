import { CursorRefused, type DevicesView, type VoiceView, type UpdateView, type SignedUpdateView, type StorageView, type RealtimeView, type GoogleView, type MailItem, type CalendarItem, type GithubRepo, type AgentsView, type CredentialsView, type LearningView, type WorkflowsView, type KnowledgePassage, type KnowledgeStatus, type SyncReport, type ToolAuditRow, type ToolsStatus, type FsList, type FsRead, type FsSearch, type Requested, type AgentView, type SkillInfo, type DotNote, type AiAnalytics, type CommandResult, type AiStatus, type ArtifactContent, type CaptionList, type CoreBridge, type Frame, type Host, type ProjectSummary, type ProjectView, type MemoryItem, type PolicyView, type Snapshot, type AiTest, type ModelsView } from "./types";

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
    async listProjects() { return JSON.parse(await call("get.projects")) as ProjectSummary[]; },
    async openProject(id) { return JSON.parse(await call("get.project", id)) as ProjectView; },
    async createProject(name) { return await call("workspace.project.create", JSON.stringify({ name }), crypto.randomUUID()); },
    async addMessage(project, conversation, role, format, body) {
      await call("workspace.message.add", JSON.stringify({ project, conversation, role, format, body }), crypto.randomUUID());
    },
    async say(project, conversation, text, speak = false) {
      await call("conversation.say", JSON.stringify({ project, conversation, text, speak }), crypto.randomUUID());
    },
    async polish(text) { return JSON.parse(await call("text.polish", JSON.stringify({ text }), crypto.randomUUID())) as { text: string; changes: { from: string; to: string }[] }; },
    async getArtifact(id) { return JSON.parse(await call("get.artifact", id)) as ArtifactContent; },
    async pauseTask(id) { await call("task.pause", id, crypto.randomUUID()); },
    async resumeTask(id) { await call("task.resume", id, crypto.randomUUID()); },
    async host() { return JSON.parse(await call("get.host")) as Host; },
    async snapshot() { return JSON.parse(await call("get.snapshot")) as Snapshot; },
    async decideApproval(id, grant) { await call("approval.decide", `${grant ? "grant" : "deny"} ${id}`, crypto.randomUUID()); },
    async cancelTask(id) { await call("task.cancel", id, crypto.randomUUID()); },
    async memory(query) { return (JSON.parse(await call("get.memory", JSON.stringify({ query: query ?? "", limit: 100 }))) as { items: MemoryItem[] }).items; },
    async forgetMemory(id) { await call("memory.forget", id, crypto.randomUUID()); },
    async policy() { return JSON.parse(await call("get.policy")) as PolicyView; },
    async setPolicy(layer, subject, level) { return JSON.parse(await call("set.policy", JSON.stringify({ layer, subject, level }), crypto.randomUUID())) as PolicyView; },
    async emergencyStop(reason) { await call("emergency.trip", reason, crypto.randomUUID()); },
    async resume() { await call("emergency.resume", "", crypto.randomUUID()); },
    async aiTest() { return JSON.parse(await call("ai.test", "{}", crypto.randomUUID())) as AiTest; },
    async models() { return JSON.parse(await call("get.models")) as ModelsView; },
    async requestModel(id) { await call("models.request", JSON.stringify({ id }), crypto.randomUUID()); },
    async removeModel(id) { return JSON.parse(await call("models.remove", JSON.stringify({ id }), crypto.randomUUID())) as ModelsView; },
    async ai() { return JSON.parse(await call("get.ai")) as AiStatus; },
    async updateCheck() { return JSON.parse(await call("update.check", "{}", crypto.randomUUID())) as UpdateView; },
    async openLink(url) { await call("link.open", JSON.stringify({ url }), crypto.randomUUID()); },
    async signedUpdate() { return JSON.parse(await call("update.signed.check", "{}", crypto.randomUUID())) as SignedUpdateView; },
    async installUpdate() { await call("update.signed.install", "{}", crypto.randomUUID()); },
    async realtime() { return JSON.parse(await call("get.realtime")) as RealtimeView; },
    async setRealtime(p) { return JSON.parse(await call("realtime.set", JSON.stringify(p), crypto.randomUUID())) as RealtimeView; },
    async storage() { return JSON.parse(await call("get.storage")) as StorageView; },
    async storageClear(id) { return JSON.parse(await call("storage.clear", JSON.stringify({ id }), crypto.randomUUID())) as { id: string; freed: number }; },
    async updateOpen() { await call("update.open", "{}", crypto.randomUUID()); },
    async speech() { return JSON.parse(await call("get.speech")) as { voice: string | null; rate: number }; },
    async voices() { return (JSON.parse(await call("get.voices")) as { voices: { name: string; lang: string }[] }).voices; },
    async setSpeech(change) { return JSON.parse(await call("voice.choose", JSON.stringify(change), crypto.randomUUID())) as { voice: string | null; rate: number }; },
    async previewVoice() { await call("speech.preview", "", crypto.randomUUID()); },
    async voice() { return JSON.parse(await call("get.voice")) as VoiceView; },
    async setWake(on) { return JSON.parse(await call("voice.wake.request", JSON.stringify({ wake: on }), crypto.randomUUID())) as VoiceView; },
    async setAiQuota(window, maxRequests, maxTokens) { return JSON.parse(await call("set.ai.quota", JSON.stringify({ window, max_requests: maxRequests, max_tokens: maxTokens }), crypto.randomUUID())) as AiStatus; },
    async knowledge() { return JSON.parse(await call("get.knowledge")) as KnowledgeStatus; },
    async searchKnowledge(query) { return (JSON.parse(await call("get.knowledge.search", JSON.stringify({ query, limit: 10 }))) as { passages: KnowledgePassage[] }).passages; },
    async syncKnowledge() { return JSON.parse(await call("knowledge.sync", "{}", crypto.randomUUID())) as SyncReport; },
    async tools() { return JSON.parse(await call("get.tools")) as ToolsStatus; },
    async toolAudit() { return (JSON.parse(await call("get.tools.audit", JSON.stringify({ limit: 20 }))) as { records: ToolAuditRow[] }).records; },
    async fsList(path) { return JSON.parse(await call("tool.run", JSON.stringify({ tool: "fs.list", args: { path } }), crypto.randomUUID())).data as FsList; },
    async fsRead(path) { return JSON.parse(await call("tool.run", JSON.stringify({ tool: "fs.read", args: { path } }), crypto.randomUUID())).data as FsRead; },
    async fsSearch(path, mode, query) { return JSON.parse(await call("tool.run", JSON.stringify({ tool: "fs.search", args: { path, mode, query } }), crypto.randomUUID())).data as FsSearch; },
    async requestFileChange(req) { return JSON.parse(await call("file.request", JSON.stringify(req), crypto.randomUUID())) as Requested; },
    async requestCommand(req) { return JSON.parse(await call("proc.request", JSON.stringify(req), crypto.randomUUID())) as Requested; },
    async commandResult(approval) { return JSON.parse(await call("get.proc.result", JSON.stringify({ approval }))) as CommandResult; },
    async dot() { return (JSON.parse(await call("get.dot", "{}")) as { inbox: DotNote[] }).inbox; },
    async dotAct(id) { await call("dot.act", JSON.stringify({ id }), crypto.randomUUID()); },
    async dotName() { return (JSON.parse(await call("get.dot_name", "{}")) as { name: string }).name; },
    async analytics() { return JSON.parse(await call("get.analytics", "{}")) as AiAnalytics; },
    async setAnalyticsBudget(usd) { return (JSON.parse(await call("analytics.budget", JSON.stringify({ usd }), crypto.randomUUID())) as { budget_micros: number }).budget_micros; },
    async dotAutonomy() { return (JSON.parse(await call("get.dot_autonomy", "{}")) as { on: boolean }).on; },
    async dotSetAutonomy(on) { return (JSON.parse(await call("dot.autonomy", JSON.stringify({ on }), crypto.randomUUID())) as { on: boolean }).on; },
    async dotRename(name) { return (JSON.parse(await call("dot.rename", JSON.stringify({ name }), crypto.randomUUID())) as { name: string }).name; },
    async dotDismiss(id) { await call("dot.dismiss", JSON.stringify({ id }), crypto.randomUUID()); },
    async reminderDone(id) { await call("reminder.done", JSON.stringify({ id }), crypto.randomUUID()); },
    async setMailCloud(on) { return JSON.parse(await call("mail.cloud", JSON.stringify({ on }), crypto.randomUUID())) as Requested | { mail_cloud: false }; },
    async setCalendarCloud(on) { return JSON.parse(await call("calendar.cloud", JSON.stringify({ on }), crypto.randomUUID())) as Requested | { calendar_cloud: false }; },
    async setMemoryCloud(on) { return JSON.parse(await call("memory.cloud", JSON.stringify({ on }), crypto.randomUUID())) as Requested | { memory_cloud: false }; },
    async setScreenCloud(on) { return JSON.parse(await call("ui.cloud", JSON.stringify({ on }), crypto.randomUUID())) as Requested | { screen_cloud: false }; },
    async setWebHost(host, on) { return JSON.parse(await call("web.host", JSON.stringify({ host, on }), crypto.randomUUID())) as Requested | { web: false }; },
    async setUiDenied(program, on) { return JSON.parse(await call("ui.deny", JSON.stringify({ program, on }), crypto.randomUUID())) as Requested | { ui_denied: string[] }; },
    async setFolderCloud(path, on) { return JSON.parse(await call("folder.cloud", JSON.stringify({ path, on }), crypto.randomUUID())) as Requested | { cloud: false }; },
    async agent() { return JSON.parse(await call("get.agentrun", "{}")) as AgentView; },
    async skills() { return JSON.parse(await call("get.skills", "{}")) as SkillInfo[]; },
    async runSkill(id, params) { await call("skill.run", JSON.stringify({ id, params }), crypto.randomUUID()); },
    async startAgent(role, goal) { await call("agentrun.start", JSON.stringify({ role, goal }), crypto.randomUUID()); },
    async stopAgent() { await call("agentrun.stop", "{}", crypto.randomUUID()); },
    async requestFolder(path) { return JSON.parse(await call("folder.request", JSON.stringify({ path }), crypto.randomUUID())) as Requested; },
    async removeFolder(path) { return JSON.parse(await call("folder.remove", JSON.stringify({ path }), crypto.randomUUID())) as ToolsStatus; },
    async credentials() { return JSON.parse(await call("get.credentials")) as CredentialsView; },
    async saveCredential(id, value) { await call("credential.set", JSON.stringify({ id, value }), crypto.randomUUID()); },
    async clearCredential(id) { await call("credential.clear", JSON.stringify({ id }), crypto.randomUUID()); },
    async githubCheck() { return JSON.parse(await call("github.check", "{}", crypto.randomUUID())) as { connected: boolean; login: string }; },
    async githubRepos() { return (JSON.parse(await call("github.repos", "{}", crypto.randomUUID())) as { repos: GithubRepo[] }).repos; },
    async google() { return JSON.parse(await call("get.google")) as GoogleView; },
    async googleBegin(service) { await call("google.begin", JSON.stringify({ service }), crypto.randomUUID()); },
    async googleDisconnect(service) { await call("google.disconnect", JSON.stringify({ service }), crypto.randomUUID()); },
    async googleGmail() { return JSON.parse(await call("google.gmail", "{}", crypto.randomUUID())) as { unread: number; messages: MailItem[] }; },
    async googleCalendar() { return JSON.parse(await call("google.calendar", "{}", crypto.randomUUID())) as { events: CalendarItem[] }; },
    async coreLog() { return (await invoke("core_log_tail")) as string; },
    async workflows() { return JSON.parse(await call("get.workflows")) as WorkflowsView; },
    async devices() { return JSON.parse(await call("get.devices")) as DevicesView; },
    async requestDevice(name, publicKey, capabilities, days) { await call("device.request", JSON.stringify({ name, public_key: publicKey, capabilities, days }), crypto.randomUUID()); },
    async requestAgent(profile, hours) { await call("agent.request", JSON.stringify({ profile, hours }), crypto.randomUUID()); },
    async revokeDevice(id) { await call("device.revoke", JSON.stringify({ id }), crypto.randomUUID()); },
    async resolveReconciliation(id, how) { await call("reconciliation.resolve", JSON.stringify({ id, how }), crypto.randomUUID()); },
    async retireAgent(id) { await call("agent.retire", JSON.stringify({ id }), crypto.randomUUID()); },
    async agents() { return JSON.parse(await call("get.agents")) as AgentsView; },
    async setLearningConsent(scope, granted) { return JSON.parse(await call("learning.consent", JSON.stringify({ scope, granted }), crypto.randomUUID())) as LearningView; },
    async deleteLearning() { return JSON.parse(await call("learning.delete", "{}", crypto.randomUUID())) as LearningView; },
    async learning() { return JSON.parse(await call("get.learning")) as LearningView; },
    async captions(after) { return JSON.parse(await call("get.captions", String(after))) as CaptionList; },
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
