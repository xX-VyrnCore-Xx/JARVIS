import type { ApprovalRow, EventRow, Frame, IncidentRow, Snapshot, TaskRow } from "./types";

/** The UI's whole picture of the core. It is rebuilt from a snapshot and moved forward by events. */
export interface View {
  cursor: number;
  coreState: string;
  tasks: TaskRow[];
  approvals: ApprovalRow[];
  incidents: IncidentRow[];
  /** Tasks whose last effect may or may not have happened; they wait for the owner. */
  reconciliations: { id: string; task_id: string; reason: string }[];
  /** The microphone is open, the assistant is speaking, the assistant is working out an answer. */
  listening: boolean;
  speaking: boolean;
  thinking: boolean;
  voiceError: string | null;
  /** Something happened that the event alone does not describe: take a new snapshot. */
  stale: boolean;
}

export const EMPTY: View = { cursor: 0, coreState: "UNKNOWN", tasks: [], approvals: [], incidents: [], reconciliations: [], listening: false, speaking: false, thinking: false, voiceError: null, stale: false };

export function fromSnapshot(s: Snapshot): View {
  return {
    cursor: s.cursor, coreState: s.state, tasks: s.tasks, approvals: s.approvals,
    incidents: s.incidents, reconciliations: s.reconciliations ?? [], stale: false,
    // Only a microphone counts as listening: an open screen capture is not the assistant hearing you.
    listening: (s.capture?.active ?? []).some((c) => c.kind === "microphone"),
    speaking: s.speech?.speaking ?? false, thinking: s.speech?.thinking ?? false, voiceError: null,
  };
}

const TASK_STATE: Record<string, string> = {
  "task.queued": "QUEUED", "task.done": "DONE", "task.cancelled": "CANCELLED",
  "task.cancel_requested": "CANCEL_REQUESTED", "task.deadline_exceeded": "DEADLINE_EXCEEDED",
  "task.running": "RUNNING", "task.requeued": "QUEUED", "task.resumed": "RUNNING",
  "task.pause_requested": "PAUSE_REQUESTED", "task.pause_sent": "PAUSING",
  "task.paused": "PAUSED", "task.pause_unsupported": "RUNNING",
};
/** Events that change what the owner must decide or see beyond a task's state. */
const NEEDS_SNAPSHOT = /^(approval\.|incident\.|reconciliation\.|task\.(queued|resume_requested)$|capture\.|speech\.|conversation\.)/;

/** Apply events in order. An event at or before the cursor was already seen and is ignored, so a
 *  repeated or overlapping frame never changes the view. */
export function applyEvents(v: View, events: EventRow[]): View {
  let out = v;
  for (const e of events) {
    if (e.gseq <= out.cursor) continue;
    let tasks = out.tasks;
    let voiceError = out.voiceError;
    const next = TASK_STATE[e.kind];
    if (next && tasks.some((t) => t.id === e.aggregate)) {
      tasks = tasks.map((t) => (t.id === e.aggregate ? { ...t, state: next } : t));
    }
    if (e.kind === "voice.error") voiceError = "Voice input failed. Check microphone access, the installed model, and macOS Privacy & Security settings.";
    else if (e.kind === "voice.listening") voiceError = null;
    out = { ...out, cursor: e.gseq, tasks, voiceError, stale: out.stale || NEEDS_SNAPSHOT.test(e.kind) };
  }
  return out;
}

export function applyFrame(v: View, f: Frame): View {
  const out = applyEvents(v, f.events);
  return f.cursor > out.cursor ? { ...out, cursor: f.cursor } : out;
}

/** What the avatar and the status line say. Derived only from facts the core reported. */
export type Mood = "idle" | "working" | "attention" | "error";
export function moodOf(v: View): Mood {
  if (v.coreState !== "READY") return "error";
  if (v.incidents.length > 0) return "error";
  if (v.approvals.length > 0) return "attention";
  if (v.tasks.some((t) => t.state === "RUNNING" || t.state === "QUEUED")) return "working";
  return "idle";
}
