import { describe, expect, it } from "vitest";
import { renderHook, act } from "@testing-library/react";
import { useCoreProblem } from "../core/useCore";
import { FakeCore } from "./fake";

describe("the window says why the core does not answer", () => {
  it("shows the end of the core's log once the link has been down a few seconds, and nothing while live", async () => {
    const core = new FakeCore();
    (core as unknown as { coreLog: () => Promise<string> }).coreLog = async () => "cannot bind ipc";
    const { result, rerender } = renderHook(({ link }) => useCoreProblem(core, link, 20), { initialProps: { link: "reconnecting" as const } as { link: "live" | "reconnecting" } });
    expect(result.current).toBe("");
    await act(async () => { await new Promise((r) => setTimeout(r, 80)); });
    expect(result.current).toContain("The core is not answering");
    expect(result.current).toContain("cannot bind ipc");
    rerender({ link: "live" });
    expect(result.current).toBe("");
  });

  it("says the core has said nothing yet when its log is empty, and stays silent without a log to read", async () => {
    const core = new FakeCore();
    (core as unknown as { coreLog: () => Promise<string> }).coreLog = async () => "  ";
    const a = renderHook(() => useCoreProblem(core, "connecting", 10));
    await act(async () => { await new Promise((r) => setTimeout(r, 60)); });
    expect(a.result.current).toContain("may still be starting");
    const plain = new FakeCore();
    const b = renderHook(() => useCoreProblem(plain, "reconnecting", 10));
    await act(async () => { await new Promise((r) => setTimeout(r, 60)); });
    expect(b.result.current).toBe("");
  });
});
