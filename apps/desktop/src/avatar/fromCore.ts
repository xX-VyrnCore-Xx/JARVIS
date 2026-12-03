import type { View } from "../core/state";
import type { AvatarEvent } from "./machine";

const active = (v: View) => v.tasks.filter((t) => t.state === "RUNNING" || t.state === "QUEUED").length;
const heard = (v: View) => v.approvals.length > 0 || v.listening;
const faulty = (v: View) => v.coreState !== "READY" || v.incidents.length > 0;

/** The typed events that take the avatar from what the core showed before to what it shows now.
 *  A pending decision means the system is waiting for the owner, which looks like listening. */
export function eventsBetween(a: View, b: View): AvatarEvent[] {
  const out: AvatarEvent[] = [];
  const [x, y] = [active(a), active(b)];
  for (let i = x; i < y; i++) out.push({ type: "work_started" });
  for (let i = y; i < x; i++) out.push({ type: "work_finished" });
  // Waiting for a decision and an open microphone both look like listening; it stops only when neither is left.
  if (!heard(a) && heard(b)) out.push({ type: "listening_started" });
  if (heard(a) && !heard(b)) out.push({ type: "listening_stopped" });
  if (!a.speaking && b.speaking) out.push({ type: "speaking_started" });
  if (a.speaking && !b.speaking) out.push({ type: "speaking_stopped" });
  if (!a.thinking && b.thinking) out.push({ type: "thinking_started" });
  if (a.thinking && !b.thinking) out.push({ type: "thinking_stopped" });
  if (!faulty(a) && faulty(b)) out.push({ type: "fault" });
  if (faulty(a) && !faulty(b)) out.push({ type: "fault_cleared" });
  return out;
}
