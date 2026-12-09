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

import { noticesOf } from "../screens/Hud";
import { STATE_WORDS } from "../screens/format";
const more = JSON.parse(readFileSync(resolve(process.cwd(), "../../protocols/view.v1.cases.json"), "utf8")) as {
  notices: { name: string; snapshot: Snapshot; expect: [string, string][] }[];
  activity: { name: string; snapshot: Snapshot; expect: [string, string, string][] }[];
};
describe("test_design_system_005_shared_notices_and_activity", () => {
  it.each(more.notices.map((c) => [c.name, c] as const))("notices: %s", (_n, c) => {
    expect(noticesOf(fromSnapshot(c.snapshot)).map((n) => [n.title, n.text])).toEqual(c.expect);
  });
  it.each(more.activity.map((c) => [c.name, c] as const))("activity: %s", (_n, c) => {
    const rows = fromSnapshot(c.snapshot).tasks.slice(0, 4).map((t) => [
      t.id.slice(0, 8),
      `${STATE_WORDS[t.state] ?? t.state}${t.origin === "autonomous" ? ", by JARVIS" : ""}`,
      t.state === "DONE" ? "ok" : t.state === "RUNNING" || t.state === "QUEUED" ? "warn" : "idle",
    ]);
    expect(rows).toEqual(c.expect);
  });
});
