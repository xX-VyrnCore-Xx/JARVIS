import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { applyEvents, fromSnapshot, moodOf } from "../core/state";
import type { EventRow, Snapshot } from "../core/types";

// The same file is read by the Swift client (apps/macos): both must agree on every case.
const cases = JSON.parse(readFileSync(resolve(process.cwd(), "../../protocols/view.v1.cases.json"), "utf8")) as {
  snapshots: { name: string; snapshot: Snapshot; expect: { mood: string; listening: boolean; speaking: boolean; thinking: boolean } }[];
  events: { name: string; snapshot: Snapshot; events: EventRow[]; expect: { cursor: number; task_states: Record<string, string>; stale: boolean } }[];
};

describe("test_design_system_004_the_shared_view_cases", () => {
  it.each(cases.snapshots.map((c) => [c.name, c] as const))("snapshot: %s", (_n, c) => {
    const v = fromSnapshot(c.snapshot);
    expect({ mood: moodOf(v), listening: v.listening, speaking: v.speaking, thinking: v.thinking }).toEqual(c.expect);
  });
  it.each(cases.events.map((c) => [c.name, c] as const))("events: %s", (_n, c) => {
    const v = applyEvents(fromSnapshot(c.snapshot), c.events);
    expect(v.cursor).toBe(c.expect.cursor);
    expect(Object.fromEntries(v.tasks.map((t) => [t.id, t.state]))).toEqual(c.expect.task_states);
    expect(v.stale).toBe(c.expect.stale);
  });
});
