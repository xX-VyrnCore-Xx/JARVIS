import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { Overview, creditUse } from "../screens/Overview";
import { fromSnapshot } from "../core/state";
import { approval, snapshot, task } from "./fake";
import type { AiStatus } from "../core/types";

const ai = (over: Partial<AiStatus> = {}): AiStatus => ({ configured: true, ready: true, provider: "nvidia-nim", model: "m", prompt_only: true, blockers: [], credits: [], ...over });
const policy = { ceilings: [], safe_mode: false };

describe("TEST-UX-901 the overview says in words what JARVIS is doing and what is missing", () => {
  it("counts work, decisions and problems and names the strictest autonomy when none is set", () => {
    const view = fromSnapshot(snapshot({
      tasks: [task("a", "RUNNING"), task("b", "QUEUED"), task("c", "DONE")], approvals: [approval()],
      incidents: [{ id: "i", kind: "k", detail: "d", at: 0 }],
    }));
    render(<Overview view={view} policy={policy} ai={ai()} memories={1} host={{ level: "NORMAL", pressure: "Warn", thermal: "Fair", swap_used_mib: 0 }} />);
    const o = within(screen.getByRole("region", { name: "Overview" }));
    expect(o.getByText("1 running, 1 waiting")).toBeTruthy();
    expect(o.getByText("1 waiting for you")).toBeTruthy();
    expect(o.getByText("1 open")).toBeTruthy();
    expect(o.getByText("L0")).toBeTruthy();
    expect(o.getByText("1 item")).toBeTruthy();
    expect(o.getByText("busy load")).toBeTruthy();
  });

  it("says safe mode and why the cloud answer is not ready, and shows how much free credit is used", async () => {
    const view = fromSnapshot(snapshot());
    const { container } = render(<Overview view={view} policy={{ ceilings: [], safe_mode: true }}
      ai={ai({ ready: false, blockers: ["no key"], credits: [{ window: "day", requests: 9, max_requests: 10, tokens: 10, max_tokens: 1000 }] })}
      memories={0} host={null} />);
    expect(screen.getByText("Safe mode")).toBeTruthy();
    expect(screen.getByText("Not ready")).toBeTruthy();
    expect(screen.getByText("1 thing missing, see Cloud AI below")).toBeTruthy();
    expect(screen.getByText(/90% of the tightest window: almost used up/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("computes the credit share from the tightest of requests and tokens, capped at 100", () => {
    expect(creditUse(null)).toBeNull();
    expect(creditUse(ai())).toBeNull();
    expect(creditUse(ai({ credits: [{ window: "day", requests: 1, max_requests: 10, tokens: 500, max_tokens: 1000 }] }))).toBe(50);
    expect(creditUse(ai({ credits: [{ window: "day", requests: 12, max_requests: 10, tokens: 0, max_tokens: 1000 }] }))).toBe(100);
  });
});
