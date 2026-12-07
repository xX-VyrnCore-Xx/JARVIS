import { describe, expect, it } from "vitest";
import { applyEvents, applyFrame, EMPTY, fromSnapshot, moodOf, type View } from "../core/state";
import type { EventRow, Snapshot } from "../core/types";

const ev = (gseq: number, kind: string, aggregate = "t1"): EventRow => ({ gseq, aggregate, seq: 1, kind, payload: "", at: 0 });
const snap = (over: Partial<Snapshot> = {}): Snapshot => ({
  cursor: 5, state: "READY", proactive_enabled: false,
  health: { worker_pid: 1, restarts: 0, inflight: 0, quarantined: false },
  tasks: [{ id: "t1", state: "RUNNING", priority: "interactive", origin: "owner", deadline: 0 }],
  approvals: [], incidents: [], reconciliations: [], ...over,
});

describe("view reducer", () => {
  it("starts from a snapshot and follows task events", () => {
    const v = applyEvents(fromSnapshot(snap()), [ev(6, "task.done")]);
    expect(v.cursor).toBe(6);
    expect(v.tasks[0].state).toBe("DONE");
  });

  it("tracks dispatch, requeue and pause transitions in the task pipeline", () => {
    let view = fromSnapshot(snap());
    const transitions = [
      ["task.requeued", "QUEUED"], ["task.running", "RUNNING"],
      ["task.pause_requested", "PAUSE_REQUESTED"], ["task.pause_sent", "PAUSING"],
      ["task.paused", "PAUSED"], ["task.resumed", "RUNNING"],
    ];
    transitions.forEach(([kind, state], index) => {
      view = applyEvents(view, [ev(6 + index, kind)]);
      expect(view.tasks[0].state).toBe(state);
    });
  });

  it("ignores events it has already seen, in any order or repetition", () => {
    const v0 = fromSnapshot(snap());
    const once = applyEvents(v0, [ev(6, "task.done")]);
    expect(applyEvents(once, [ev(6, "task.done"), ev(5, "task.cancelled"), ev(6, "task.queued")])).toEqual(once);
    expect(applyFrame(once, { cursor: 6, events: [ev(6, "task.done")] })).toEqual(once);
  });

  it("moves the cursor with an empty heartbeat frame and never backwards", () => {
    const v0 = fromSnapshot(snap());
    expect(applyFrame(v0, { cursor: 9, events: [] }).cursor).toBe(9);
    expect(applyFrame(v0, { cursor: 2, events: [] }).cursor).toBe(5);
  });

  it("shows voice failures and clears them when listening resumes", () => {
    const failed = applyEvents(fromSnapshot(snap()), [ev(6, "voice.error", "voice")]);
    expect(failed.voiceError).toContain("Check microphone access");
    const listening = applyEvents(failed, [ev(7, "voice.listening", "voice")]);
    expect(listening.voiceError).toBeNull();
  });

  it("asks for a new snapshot when something the owner must see happened", () => {
    for (const k of ["approval.requested", "approval.executed", "incident.opened", "reconciliation.opened", "task.queued"]) {
      expect(applyEvents(fromSnapshot(snap()), [ev(6, k, "x")]).stale, k).toBe(true);
    }
    expect(applyEvents(fromSnapshot(snap()), [ev(6, "task.done")]).stale).toBe(false);
    expect(applyEvents(fromSnapshot(snap()), [ev(6, "unknown.kind")]).stale).toBe(false);
  });

  it("describes the core only with what it reported", () => {
    const v = (o: Partial<Snapshot>): View => fromSnapshot(snap(o));
    expect(moodOf(v({ tasks: [] }))).toBe("idle");
    expect(moodOf(v({}))).toBe("working");
    expect(moodOf(v({ approvals: [{ id: "a" } as never] }))).toBe("attention");
    expect(moodOf(v({ incidents: [{ id: "i" } as never], approvals: [{ id: "a" } as never] }))).toBe("error");
    expect(moodOf(v({ state: "DEGRADED" }))).toBe("error");
    expect(moodOf(EMPTY)).toBe("error"); // unknown is never shown as "ready"
  });
});
