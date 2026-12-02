// Avatar state (REQ-AVATAR-001). The visible state is derived from a few facts driven by typed events,
// so overlapping events (work finishing while speaking) cannot leave it in a wrong state, and an event
// that makes no sense (stopping something that never started) changes nothing.

export type AvatarState = "idle" | "listening" | "thinking" | "speaking" | "working" | "error";

export type AvatarEvent =
  | { type: "listening_started" } | { type: "listening_stopped" }
  | { type: "thinking_started" } | { type: "thinking_stopped" }
  | { type: "speaking_started" } | { type: "speaking_stopped" }
  | { type: "work_started" } | { type: "work_finished" }
  | { type: "fault" } | { type: "fault_cleared" };

export interface Facts { listening: boolean; thinking: boolean; speaking: boolean; works: number; fault: boolean }
export const START: Facts = { listening: false, thinking: false, speaking: false, works: 0, fault: false };

export function step(f: Facts, e: AvatarEvent): Facts {
  switch (e.type) {
    case "listening_started": return { ...f, listening: true };
    case "listening_stopped": return { ...f, listening: false };
    case "thinking_started": return { ...f, thinking: true };
    case "thinking_stopped": return { ...f, thinking: false };
    case "speaking_started": return { ...f, speaking: true };
    case "speaking_stopped": return { ...f, speaking: false };
    case "work_started": return { ...f, works: f.works + 1 };
    case "work_finished": return { ...f, works: Math.max(0, f.works - 1) };
    case "fault": return { ...f, fault: true };
    case "fault_cleared": return { ...f, fault: false };
    default: return f; // anything else (including a malformed event) is ignored
  }
}

/** A fault shows until it is cleared; then speaking, listening, thinking and working, in that order. */
export function stateOf(f: Facts): AvatarState {
  if (f.fault) return "error";
  if (f.speaking) return "speaking";
  if (f.listening) return "listening";
  if (f.thinking) return "thinking";
  if (f.works > 0) return "working";
  return "idle";
}

export function run(events: AvatarEvent[], from: Facts = START): Facts {
  return events.reduce(step, from);
}
