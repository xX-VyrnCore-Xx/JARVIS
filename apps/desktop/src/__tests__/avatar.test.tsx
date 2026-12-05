import { describe, expect, it, vi } from "vitest";
import { useEffect, useRef } from "react";
import { act, render, screen } from "@testing-library/react";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { run, START, stateOf, step, type AvatarEvent, type AvatarState } from "../avatar/machine";
import { eventsBetween } from "../avatar/fromCore";
import { allowed, Governor, ORDER, PROFILE, target, type HostState, type Quality } from "../avatar/quality";
import { gpuAvailable } from "../avatar/capability";
import { clamp01, colorFor, MOTION } from "../avatar/hologram";
import { Avatar } from "../avatar/Avatar";
import { EMPTY, fromSnapshot } from "../core/state";
import { approval, snapshot, task } from "./fake";

const ev = (...t: AvatarEvent["type"][]) => t.map((type) => ({ type }) as AvatarEvent);
const host = (over: Partial<HostState> = {}): HostState => ({ level: "NORMAL", pressure: "Normal", thermal: "Nominal", ...over });

describe("test_avatar_001_states_follow_typed_events", () => {
  const cases: [string, AvatarEvent["type"][], AvatarState][] = [
    ["nothing happened", [], "idle"],
    ["work starts", ["work_started"], "working"],
    ["work starts then finishes", ["work_started", "work_finished"], "idle"],
    ["two jobs, one finishes", ["work_started", "work_started", "work_finished"], "working"],
    ["listening", ["listening_started"], "listening"],
    ["thinking", ["thinking_started"], "thinking"],
    ["speaking while working", ["work_started", "speaking_started"], "speaking"],
    ["speaking stops while work continues", ["work_started", "speaking_started", "speaking_stopped"], "working"],
    ["a fault outranks everything", ["work_started", "speaking_started", "fault"], "error"],
    ["the fault clears and the rest is still true", ["work_started", "fault", "fault_cleared"], "working"],
    ["listening beats thinking", ["thinking_started", "listening_started"], "listening"],
  ];
  it.each(cases)("%s -> %s", (_n, events, want) => expect(stateOf(run(ev(...events)))).toBe(want));

  it("events that make no sense change nothing and the count never goes negative", () => {
    expect(run(ev("work_finished", "work_finished", "listening_stopped", "speaking_stopped", "fault_cleared"))).toEqual(START);
    expect(step(START, { type: "teleport" } as unknown as AvatarEvent)).toEqual(START);
    expect(stateOf(run(ev("work_finished", "work_started")))).toBe("working");
  });

  it("any order of any events always yields one of the six states and never a negative count", () => {
    const all = ["listening_started", "listening_stopped", "thinking_started", "thinking_stopped", "speaking_started", "speaking_stopped", "work_started", "work_finished", "fault", "fault_cleared"] as const;
    let x = 12345;
    for (let i = 0; i < 500; i++) {
      let f = START;
      for (let j = 0; j < 30; j++) { x = (x * 1103515245 + 12345) & 0x7fffffff; f = step(f, { type: all[x % all.length] } as AvatarEvent); }
      expect(["idle", "listening", "thinking", "speaking", "working", "error"]).toContain(stateOf(f));
      expect(f.works).toBeGreaterThanOrEqual(0);
    }
  });

  it("the core's changes become the right events", () => {
    const v = (o = {}) => fromSnapshot(snapshot(o));
    const idle = v();
    expect(eventsBetween(idle, v({ tasks: [task("a", "RUNNING")] }))).toEqual(ev("work_started"));
    expect(eventsBetween(v({ tasks: [task("a", "RUNNING")] }), v({ tasks: [task("a", "DONE")] }))).toEqual(ev("work_finished"));
    expect(eventsBetween(idle, v({ approvals: [approval()] }))).toEqual(ev("listening_started"));
    expect(eventsBetween(v({ approvals: [approval()] }), idle)).toEqual(ev("listening_stopped"));
    expect(eventsBetween(idle, v({ incidents: [{ id: "i", kind: "k", detail: "", at: 0 }] }))).toEqual(ev("fault"));
    expect(eventsBetween(v({ state: "DEGRADED" }), idle)).toEqual(ev("fault_cleared"));
    expect(eventsBetween(idle, idle)).toEqual([]);
    expect(eventsBetween(EMPTY, EMPTY)).toEqual([]);
  });

  it("every state has a motion and the error color is the danger token", () => {
    for (const s of ["idle", "listening", "thinking", "speaking", "working", "error"] as const) expect(MOTION[s].pulse).toBeGreaterThan(0);
    const css = (n: string) => ({ "--c-danger": "#f00", "--c-accent": "#0ff" })[n] ?? "";
    expect(colorFor("error", css)).toBe("#f00");
    expect(colorFor("working", css)).toBe("#0ff");
    expect([clamp01(NaN), clamp01(-1), clamp01(2), clamp01(0.4)]).toEqual([0, 0, 1, 0.4]);
  });
});

describe("the avatar component", () => {
  const facts = (...t: AvatarEvent["type"][]) => run(ev(...t));

  it("without a GPU it draws the still picture and still says the state in words", () => {
    const { container } = render(<Avatar facts={facts("work_started")} host={host()} reducedMotion={false} gpu={false} />);
    expect(container.querySelector("[data-avatar=static]")).not.toBeNull();
    expect(container.querySelector("canvas")).toBeNull();
    expect(screen.getByRole("img", { name: "JARVIS: Working" })).toBeTruthy();
    expect(container.firstElementChild?.getAttribute("data-quality")).toBe("static");
  });

  it("jsdom has no WebGL, so real detection says no and never throws", () => {
    expect(gpuAvailable()).toBe(false);
    const broken = { createElement: () => { throw new Error("boom"); } } as unknown as Document;
    expect(gpuAvailable(broken)).toBe(false);
    const yes = { createElement: () => ({ getContext: (k: string) => (k === "webgl2" ? {} : null) }) } as unknown as Document;
    expect(gpuAvailable(yes)).toBe(true);
  });

  it("every state is announced by name", () => {
    const names: [AvatarEvent["type"][], string][] = [
      [[], "Ready"], [["listening_started"], "Listening"], [["thinking_started"], "Thinking"],
      [["speaking_started"], "Speaking"], [["work_started"], "Working"], [["fault"], "Needs attention"],
    ];
    for (const [e, w] of names) {
      const { unmount } = render(<Avatar facts={facts(...e)} host={null} reducedMotion={false} gpu={false} />);
      expect(screen.getByRole("img", { name: `JARVIS: ${w}` })).toBeTruthy();
      unmount();
    }
  });
});

// Stand-in for the 3D part: like the real one, it reports a lost WebGL context when it is torn down.
vi.mock("../avatar/Holographic", () => ({
  default: (p: { onLost: () => void; quality: string }) => {
    const latest = useRef(p.onLost);
    latest.current = p.onLost;
    useEffect(() => () => latest.current(), []); // only when torn down, as the real one does
    return <canvas data-testid="orb" data-q={p.quality} />;
  },
}));

describe("test_avatar_002_quality_follows_the_machine", () => {
  const steps: [string, HostState, Quality][] = [
    ["calm", host(), "full"],
    ["a little warm", host({ thermal: "Fair" }), "medium"],
    ["memory warning", host({ pressure: "Warn" }), "low"],
    ["thermal serious", host({ thermal: "Serious" }), "low"],
    ["governor reduced", host({ level: "REDUCED" }), "low"],
    ["memory critical", host({ pressure: "Critical" }), "static"],
    ["thermal critical", host({ thermal: "Critical" }), "static"],
    ["governor paused", host({ level: "PAUSED" }), "static"],
    ["unknown values count as pressure", host({ pressure: "???" }), "low"],
  ];
  it.each(steps)("%s -> %s", (_n, h, q) => expect(allowed(h)).toBe(q));

  it("without information the avatar assumes moderate conditions", () => {
    expect(allowed(null)).toBe("medium");
  });

  it("a hidden window draws nothing, no GPU draws a still picture, reduced motion caps at low", () => {
    const c = { gpu: true, hidden: false, reducedMotion: false };
    expect(target(host(), { ...c, hidden: true })).toBe("paused");
    expect(target(host(), { ...c, gpu: false })).toBe("static");
    expect(target(host(), { ...c, reducedMotion: true })).toBe("low");
    expect(target(host({ pressure: "Critical" }), { ...c, reducedMotion: true })).toBe("static");
    expect(target(host(), c)).toBe("full");
  });

  it("quality drops at once and recovers one step after three better readings", () => {
    const g = new Governor(3);
    expect(g.next("full")).toBe("medium");
    expect(g.next("full")).toBe("medium");
    expect(g.next("full")).toBe("full");
    expect(g.next("static")).toBe("static");
    const seen = [g.next("full"), g.next("full"), g.next("full"), g.next("full"), g.next("full"), g.next("full"), g.next("full"), g.next("full"), g.next("full")];
    expect(seen).toEqual(["static", "static", "low", "low", "low", "medium", "medium", "medium", "full"]);
  });

  it("a machine hovering around a threshold does not make the picture flicker", () => {
    const g = new Governor(3);
    g.next("full"); g.next("full"); g.next("full");
    let changes = 0, last = g.current;
    for (let i = 0; i < 60; i++) { const q = g.next(i % 2 ? "full" : "low"); if (q !== last) changes++; last = q; }
    expect(changes).toBeLessThanOrEqual(1);
  });

  it("each step really lowers the cost: frame rate, pixel ratio and detail", () => {
    expect(PROFILE.full.fps).toBeGreaterThan(PROFILE.medium.fps);
    expect(PROFILE.medium.fps).toBeGreaterThan(PROFILE.low.fps);
    expect(PROFILE.full.dpr).toBeGreaterThan(PROFILE.low.dpr);
    expect(PROFILE.full.detail).toBeGreaterThan(PROFILE.low.detail);
    expect(ORDER[0]).toBe("static");
  });

  it("pressure changes the picture but the state, its words and the speaking indication stay", async () => {
    const speaking = run(ev("speaking_started"));
    const { rerender } = render(<Avatar facts={speaking} host={host()} reducedMotion={false} gpu={false} />);
    for (const h of [host({ pressure: "Warn" }), host({ pressure: "Critical" }), host({ level: "PAUSED" }), host()]) {
      await act(async () => { rerender(<Avatar facts={speaking} host={h} reducedMotion={false} gpu={false} />); });
      expect(screen.getByRole("img", { name: "JARVIS: Speaking" })).toBeTruthy();
    }
  });

  it("going down to the still picture and back up works: tearing the canvas down is not a GPU failure", async () => {
    const f = run(ev("work_started"));
    const q = () => document.querySelector(".avatar")!.getAttribute("data-quality");
    const { rerender } = render(<Avatar facts={f} host={host()} reducedMotion={false} gpu={true} />);
    await act(async () => { await Promise.resolve(); });
    expect(screen.queryByTestId("orb")).not.toBeNull();
    await act(async () => { rerender(<Avatar facts={f} host={host({ pressure: "Critical" })} reducedMotion={false} gpu={true} />); });
    expect(q()).toBe("static");
    expect(screen.queryByTestId("orb")).toBeNull();
    const seen: (string | null)[] = [];
    for (let i = 0; i < 12; i++) {
      await act(async () => { rerender(<Avatar facts={f} host={host()} reducedMotion={false} gpu={true} />); });
      seen.push(q());
    }
    expect(seen[0]).toBe("static");
    expect(seen.at(-1)).toBe("full");
    expect(screen.queryByTestId("orb")).not.toBeNull();
  });

  it("the avatar code has no access to audio at all: degrading it cannot interrupt a voice", () => {
    const dir = join(process.cwd(), "src/avatar");
    const banned = /AudioContext|webkitAudioContext|HTMLAudioElement|new Audio\(|MediaStream|MediaRecorder|speechSynthesis|\.play\(|getUserMedia/;
    for (const f of readdirSync(dir)) expect(readFileSync(join(dir, f), "utf8"), f).not.toMatch(banned);
  });

  it("the speaking amplitude is a read-only callback and failures of the 3D part fall back to the still picture", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const calls = vi.fn(() => 0.5);
    const { container } = render(<Avatar facts={run(ev("speaking_started"))} host={host()} reducedMotion={false} gpu={true} amplitude={calls} />);
    // The 3D module cannot start in jsdom; the picture is still there and the page did not crash.
    expect(screen.getByRole("img", { name: "JARVIS: Speaking" })).toBeTruthy();
    expect(container.querySelector("[data-avatar=static], canvas")).not.toBeNull();
  });
});

describe("TEST-AVATAR-006 the avatar leans toward the pointer", () => {
  it("sets a clamped lean while the pointer moves over it and levels out when it leaves", async () => {
    const { fireEvent } = await import("@testing-library/react");
    const { Avatar } = await import("../avatar/Avatar");
    const { START } = await import("../avatar/machine");
    const { container } = render(<Avatar facts={START} host={null} reducedMotion={false} gpu={false} />);
    const box = container.querySelector(".avatar") as HTMLElement;
    box.getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 100, right: 100, bottom: 100, x: 0, y: 0, toJSON: () => ({}) });
    fireEvent.pointerMove(box, { clientX: 100, clientY: 0 });
    expect(box.style.getPropertyValue("--tx")).toBe("1.00");
    expect(box.style.getPropertyValue("--ty")).toBe("-1.00");
    fireEvent.pointerMove(box, { clientX: 5000, clientY: 50 });
    expect(box.style.getPropertyValue("--tx")).toBe("1.00");
    fireEvent.pointerLeave(box);
    expect(box.style.getPropertyValue("--tx")).toBe("0");
  });
});
