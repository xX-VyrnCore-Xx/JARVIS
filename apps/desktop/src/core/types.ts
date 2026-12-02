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
}
export interface EventRow { gseq: number; aggregate: string; seq: number; kind: string; payload: string; at: number }
export interface Frame { cursor: number; events: EventRow[] }

export interface Host { level: string; pressure: string; thermal: string; swap_used_mib: number }

/** Everything the UI may ask of the core. The desktop shell implements it over the local socket. */
export interface CoreBridge {
  snapshot(): Promise<Snapshot>;
  host(): Promise<Host>;
  /** Start a stream after `cursor`; resolves when it ends. Calling `signal.abort()` cancels it. */
  subscribe(cursor: number, onFrame: (f: Frame) => void, signal: AbortSignal): Promise<void>;
  decideApproval(id: string, grant: boolean): Promise<void>;
  cancelTask(id: string): Promise<void>;
}

/** The core refused the cursor (it is ahead of the log): the view must be rebuilt from a snapshot. */
export class CursorRefused extends Error {}
