export const RISK: Record<string, string> = {
  R0: "none", R1: "low", R2: "moderate", R3: "high", R4: "critical",
};
export const riskWords = (r: string): string => (RISK[r] ? `${RISK[r]} risk (${r})` : "unknown risk");

/** Time left, spoken the way it is read: "14 min 5 s". Never negative. */
export function timeLeft(expiresAtMs: number, nowMs: number): string {
  const s = Math.max(0, Math.floor((expiresAtMs - nowMs) / 1000));
  return s >= 60 ? `${Math.floor(s / 60)} min ${s % 60} s` : `${s} s`;
}

export const STATE_WORDS: Record<string, string> = {
  QUEUED: "waiting", RUNNING: "running", DONE: "done", CANCELLED: "cancelled",
  CANCEL_REQUESTED: "stopping", DEADLINE_EXCEEDED: "timed out",
};
