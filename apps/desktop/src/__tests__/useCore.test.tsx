import { describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { useCore } from "../core/useCore";
import { approval, CursorRefused, ev, FakeCore, snapshot, task, until } from "./fake";

describe("test_ux_001_the_ui_is_only_a_view_of_the_core", () => {
  it("shows the snapshot, then follows the stream from the snapshot's cursor", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 10, tasks: [task("t1", "RUNNING")] })];
    core.streams = [async (_c, push) => { push({ cursor: 11, events: [ev(11, "task.done")] }); await new Promise(() => {}); }];
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.view.tasks[0]?.state === "DONE");
    expect(core.subscribedFrom).toEqual([10]);
    expect(result.current.view.cursor).toBe(11);
    expect(result.current.link).toBe("live");
  });

  it("a UI closed while a task runs and reopened later recovers the true status", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 3, tasks: [task("t1", "RUNNING")] })];
    const first = renderHook(() => useCore(core, 5));
    await until(() => first.result.current.view.tasks.length === 1);
    expect(first.result.current.view.tasks[0].state).toBe("RUNNING");
    first.unmount(); // the window is closed; the core keeps working
    core.snapshots = [snapshot({ cursor: 40, tasks: [task("t1", "DONE")] })];
    core.snapshotCalls = 0;
    const second = renderHook(() => useCore(core, 5));
    await until(() => second.result.current.view.tasks[0]?.state === "DONE");
    expect(second.result.current.view.cursor).toBe(40);
  });

  it("after a dropped connection it resumes from the last cursor it applied, with no repeats", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 5, tasks: [task("t1", "RUNNING")] })];
    core.streams = [
      async (_c, push) => { push({ cursor: 7, events: [ev(6, "task.cancel_requested"), ev(7, "task.cancelled")] }); throw new Error("socket closed"); },
      async (_c, push) => { push({ cursor: 8, events: [ev(7, "task.cancelled"), ev(8, "task.done", "other")] }); await new Promise(() => {}); },
    ];
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.view.cursor === 8);
    expect(core.subscribedFrom).toEqual([5, 7]);
    expect(core.snapshotCalls).toBe(1);
    expect(result.current.view.tasks[0].state).toBe("CANCELLED");
  });

  it("takes a new snapshot when the core refuses the cursor", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 99 }), snapshot({ cursor: 4, tasks: [task("t9", "QUEUED")] })];
    core.streams = [async () => { throw new CursorRefused("ahead of the log"); }];
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.view.tasks[0]?.id === "t9");
    expect(core.snapshotCalls).toBe(2);
    expect(core.subscribedFrom).toEqual([99, 4]);
  });

  it("takes a new snapshot when an approval or incident event arrives", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 1 }), snapshot({ cursor: 3, approvals: [approval()] })];
    core.streams = [async (_c, push) => { push({ cursor: 2, events: [ev(2, "approval.requested", "a1")] }); await new Promise(() => {}); }];
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.view.approvals.length === 1);
    expect(core.subscribedFrom).toEqual([1, 3]);
  });

  it("reports the link honestly while the core is unreachable", async () => {
    const core = new FakeCore();
    core.snapshot = async () => { throw new Error("no core"); };
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.link === "reconnecting");
    expect(result.current.view.coreState).toBe("UNKNOWN");
  });

  it("decisions go to the core and then the view is refreshed", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot({ cursor: 1, approvals: [approval()] }), snapshot({ cursor: 2 })];
    const { result } = renderHook(() => useCore(core, 5));
    await until(() => result.current.view.approvals.length === 1);
    await act(async () => { await result.current.decide("a1", true); await result.current.cancel("t1"); });
    expect(core.decided).toEqual([["a1", true]]);
    expect(core.cancelled).toEqual(["t1"]);
    await until(() => result.current.view.approvals.length === 0);
  });
});
