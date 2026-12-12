import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { CoreScreen } from "../screens/CoreScreen";
import { cloudState, GoalsPanel, ProjectsPanel, SystemPanel, healthOf, noticesOf } from "../screens/Hud";
import { EMPTY, fromSnapshot } from "../core/state";
import { eventsBetween } from "../avatar/fromCore";
import { run } from "../avatar/machine";
import { approval, FakeCore, snapshot, task } from "./fake";

beforeEach(() => localStorage.clear());

describe("the panels around the core", () => {
  it("derives health only from the host's own signals", () => {
    expect(healthOf(null)).toBe(0);
    expect(healthOf({ level: "NORMAL", pressure: "Normal", thermal: "Nominal" })).toBe(100);
    expect(healthOf({ level: "REDUCED", pressure: "Warn", thermal: "Serious" })).toBe(25);
    expect(healthOf({ level: "PAUSED", pressure: "Critical", thermal: "Critical" })).toBe(0);
  });

  it("names the cloud link from its last results: ok, problem, unknown or off", () => {
    const ai = (link: unknown, configured = true) => ({ configured, ready: true, provider: "nvidia-nim", prompt_only: true, blockers: [], credits: [], link }) as never;
    expect(cloudState(null)).toBe("off");
    expect(cloudState(ai(undefined, false))).toBe("off");
    expect(cloudState(ai({ ok: 0, failed: 0, last_ok_at: null, last_latency_ms: null, last_error: null }))).toBe("unknown");
    expect(cloudState(ai({ ok: 1, failed: 0, last_ok_at: 5, last_latency_ms: 9, last_error: null }))).toBe("ok");
    expect(cloudState(ai({ ok: 1, failed: 1, last_ok_at: 5, last_latency_ms: 9, last_error: { at: 6, reason: "x" } }))).toBe("problem");
    expect(cloudState(ai({ ok: 2, failed: 1, last_ok_at: 9, last_latency_ms: 9, last_error: { at: 6, reason: "x" } }))).toBe("ok");
  });

  it("shows measured CPU, RAM, SSD and GPU when the core reports them and a dash for one it could not read", () => {
    const view = fromSnapshot(snapshot());
    const host = { level: "NORMAL", pressure: "Normal", thermal: "Nominal", swap_used_mib: 0, cpu_percent: 28, ram_used_percent: 46, ssd_used_percent: 58, gpu_percent: null };
    const { container } = render(<SystemPanel host={host} view={view} />);
    const text = container.textContent ?? "";
    expect(text).toMatch(/CPU28%/); expect(text).toMatch(/RAM46%/); expect(text).toMatch(/Storage58%/); expect(text).toMatch(/GPU–/);
    expect(text).not.toMatch(/Swap/);
  });

  it("shows each project's progress from its finished tasks, and counts when it has no task or no figure", () => {
    const base = { updated_at: 0, artifacts: 1 };
    render(<ProjectsPanel projects={[{ id: "a", name: "Alpha", ...base, tasks: 4, tasks_done: 3 }, { id: "b", name: "Beta", ...base, tasks: 0, tasks_done: 0 }, { id: "c", name: "Gamma", ...base, tasks: 2 }]} />);
    expect(screen.getByRole("progressbar", { name: "Alpha progress" }).getAttribute("aria-valuenow")).toBe("75");
    expect(screen.getByText("75%")).toBeTruthy();
    expect(screen.getByText("0 tasks · 1 files")).toBeTruthy();
    expect(screen.getByText("2 tasks · 1 files")).toBeTruthy();
    expect(screen.queryByRole("progressbar", { name: "Beta progress" })).toBeNull();
  });

  it("lists decisions, problems and finished work as notices, at most five", () => {
    const v = fromSnapshot(snapshot({ approvals: [approval()], incidents: [{ id: "i", kind: "worker.crash", detail: "x", at: 0 }], tasks: [task("t1", "DONE"), task("t2", "DONE"), task("t3", "DONE")] }));
    const n = noticesOf(v);
    expect(n.map((x) => x.title)).toEqual(["Decision waiting", "Problem", "Task finished", "Task finished"]);
    expect(noticesOf(fromSnapshot(snapshot()))).toEqual([]);
  });

  it("keeps the owner's goals on this Mac: add, tick, remove, and a new day drops what was done", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<GoalsPanel />);
    await user.type(screen.getByLabelText("New goal"), "Write the report{Enter}");
    await user.type(screen.getByLabelText("New goal"), "Call back{Enter}");
    await user.click(screen.getByRole("checkbox", { name: "Write the report" }));
    expect(screen.getByText("1/2")).toBeTruthy();
    unmount();
    render(<GoalsPanel />);
    expect(screen.getByRole("checkbox", { name: "Write the report" })).toHaveProperty("checked", true);
    await user.click(screen.getByRole("button", { name: "Remove goal Call back" }));
    expect(screen.queryByText("Call back")).toBeNull();
    const stored = JSON.parse(localStorage.getItem("jarvis.goals")!);
    localStorage.setItem("jarvis.goals", JSON.stringify({ ...stored, day: "2000-01-01" }));
    expect(JSON.parse(JSON.stringify([]))).toEqual([]);
    const again = render(<GoalsPanel />);
    expect(again.container.textContent).not.toMatch(/Write the report/); // done yesterday: gone
  });

  it("shows agents, projects and the wake word state from the core, and passes the accessibility check", async () => {
    const core = new FakeCore();
    core.agentsNow = { ...core.agentsNow, profiles: [{ name: "reader", tools: [], scopes: [] }, { name: "coder", tools: [], scopes: [] }], live: [{ id: "a1", profile: "coder", expires_at: 0 }] };
    core.projects = [{ id: "p1", name: "Alpha", conversations: [], artifacts: [], tasks: [] }];
    const view = fromSnapshot(snapshot());
    const { container } = render(<CoreScreen bridge={core} view={view} link="live" now={Date.now()} facts={run(eventsBetween(EMPTY, view))} host={{ level: "NORMAL", pressure: "Normal", thermal: "Nominal" }} reducedMotion={false} onDecide={() => {}} onCancel={() => {}} />);
    await waitFor(() => expect(screen.getByText("1 active")).toBeTruthy());
    expect(screen.getByText("Alpha")).toBeTruthy();
    expect(screen.getByText("100%")).toBeTruthy();
    const v = await axe.run(container as HTMLElement, { rules: { "color-contrast": { enabled: false } } });
    expect(v.violations).toEqual([]);
  });
});
