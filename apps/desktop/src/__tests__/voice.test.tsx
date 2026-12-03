import { describe, expect, it } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import axe from "axe-core";
import { App } from "../App";
import { applyEvents, EMPTY, fromSnapshot } from "../core/state";
import { eventsBetween } from "../avatar/fromCore";
import { run, stateOf, START } from "../avatar/machine";
import { Captions } from "../ui/Captions";
import { approval, ev, FakeCore, snapshot } from "./fake";

const mic = { active: [{ id: "c1", kind: "microphone", scope: "*", since: 1 }] };
const screenCap = { active: [{ id: "c2", kind: "screen", scope: "*", since: 1 }] };
const said = (over = {}) => fromSnapshot(snapshot({ speech: { speaking: false, thinking: false }, ...over }));
const state = (a: Parameters<typeof eventsBetween>[0], b: Parameters<typeof eventsBetween>[1]) => stateOf(run(eventsBetween(a, b)));

describe("test_avatar_001_voice_states_come_from_what_the_core_reported", () => {
  it("an open microphone is listening, and an open screen capture is not", () => {
    expect(fromSnapshot(snapshot({ capture: mic })).listening).toBe(true);
    expect(fromSnapshot(snapshot({ capture: screenCap })).listening).toBe(false);
    expect(fromSnapshot(snapshot()).listening).toBe(false);
  });

  it("speaking and thinking follow the snapshot, and speaking outranks listening", () => {
    expect(state(EMPTY, said({ speech: { speaking: false, thinking: true } }))).toBe("thinking");
    expect(state(EMPTY, said({ speech: { speaking: true, thinking: false } }))).toBe("speaking");
    expect(state(EMPTY, said({ capture: mic }))).toBe("listening");
    expect(state(EMPTY, said({ capture: mic, speech: { speaking: true, thinking: false } }))).toBe("speaking");
    const talking = said({ speech: { speaking: true, thinking: false } });
    expect(state(talking, said())).toBe("idle");
    expect(stateOf(run(eventsBetween(EMPTY, talking), START))).toBe("speaking");
  });

  it("closing the microphone does not end listening while a decision is still waiting", () => {
    const both = said({ capture: mic, approvals: [approval()] });
    const waiting = said({ approvals: [approval()] });
    const e = run([...eventsBetween(EMPTY, both), ...eventsBetween(both, waiting)]);
    expect(stateOf(e)).toBe("listening");
    expect(stateOf(run([...eventsBetween(EMPTY, both), ...eventsBetween(both, waiting), ...eventsBetween(waiting, said())]))).toBe("idle");
  });

  it("events about capture, speech and conversation make the view ask for a new snapshot", () => {
    for (const kind of ["capture.started", "capture.stopped", "speech.started", "speech.finished", "speech.stopped", "conversation.turn"]) {
      expect(applyEvents(EMPTY, [ev(1, kind)]).stale, kind).toBe(true);
    }
    expect(applyEvents(EMPTY, [ev(1, "voice.wake")]).stale).toBe(false);
  });
});

describe("test_ux_003_captions", () => {
  it("shows what was said as plain text, announces the newest, and has no accessibility violations", async () => {
    const { container } = render(<Captions lines={["first", "<img src=x onerror=alert(1)> second"]} />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("p.latest")?.textContent).toBe("<img src=x onerror=alert(1)> second");
    expect(screen.getByRole("status").textContent).toContain("second");
    const v = (await axe.run(container as HTMLElement, { rules: { "color-contrast": { enabled: false } } })).violations;
    expect(v.map((x) => x.id)).toEqual([]);
  });

  it("shows nothing when nothing was said", () => {
    const { container } = render(<Captions lines={[]} />);
    expect(container.textContent).toBe("");
  });

  it("the window shows every spoken sentence, reading after the last one it had and keeping only the latest few", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot()];
    core.captionList = [{ seq: 1, text: "one" }, { seq: 2, text: "two" }];
    render(<App bridge={core} />);
    await waitFor(() => expect(screen.getByLabelText("Captions").textContent).toContain("two"), { timeout: 3000 });
    core.captionList.push({ seq: 3, text: "three" }, { seq: 4, text: "four" });
    await waitFor(() => expect(screen.getByLabelText("Captions").textContent).toContain("four"), { timeout: 4000 });
    const text = screen.getByLabelText("Captions").textContent ?? "";
    expect(text).not.toContain("one");
    expect(core.captionCalls.slice(0, 2)).toEqual([0, 2]);
  });

  it("a core that restarted is read from the start again", async () => {
    const core = new FakeCore();
    core.snapshots = [snapshot()];
    core.captionList = [{ seq: 5, text: "before" }];
    render(<App bridge={core} />);
    await waitFor(() => expect(screen.queryByLabelText("Captions")?.textContent).toContain("before"), { timeout: 3000 });
    core.captionList = [{ seq: 1, text: "after the restart" }];
    await waitFor(() => expect(core.captionCalls.length).toBeGreaterThan(2), { timeout: 4000 });
    await act(async () => { await new Promise((r) => setTimeout(r, 1200)); });
    await waitFor(() => expect(screen.getByLabelText("Captions").textContent).toContain("after the restart"), { timeout: 4000 });
  });
});
