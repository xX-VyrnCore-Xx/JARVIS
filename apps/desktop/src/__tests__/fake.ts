import { CursorRefused, type CoreBridge, type EventRow, type Frame, type Host, type Snapshot } from "../core/types";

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
}
export { CursorRefused };
export const until = async (f: () => boolean, ms = 2000) => {
  const t = Date.now();
  while (!f()) { if (Date.now() - t > ms) throw new Error("timeout"); await new Promise((r) => setTimeout(r, 5)); }
};
