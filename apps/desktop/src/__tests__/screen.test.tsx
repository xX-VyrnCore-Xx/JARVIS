import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { CoreScreen } from "../screens/CoreScreen";
import { EMPTY, fromSnapshot } from "../core/state";
import { eventsBetween } from "../avatar/fromCore";
import { run } from "../avatar/machine";
import { approval, snapshot, task } from "./fake";
import type { Link } from "../core/useCore";

const NOW = Date.now();
function setup(over = {}, link: Link = "live") {
  const onDecide = vi.fn();
  const onCancel = vi.fn();
  const view = fromSnapshot(snapshot(over));
  const facts = run(eventsBetween(EMPTY, view));
  const ui = render(<CoreScreen view={view} link={link} now={NOW} facts={facts} host={null} reducedMotion={false} onDecide={onDecide} onCancel={onCancel} />);
  return { ...ui, onDecide, onCancel, user: userEvent.setup() };
}
// Contrast is checked on the tokens (theme.test.ts); jsdom cannot compute it from CSS.
const audit = async (el: Element) => (await axe.run(el as HTMLElement, { rules: { "color-contrast": { enabled: false } } })).violations;

describe("test_design_system_001_the_core_screen_has_no_sidebar", () => {
  it("is a single main region with no persistent navigation or complementary area", () => {
    const { container } = setup({ tasks: [task("t1", "RUNNING")] });
    expect(container.querySelectorAll("main")).toHaveLength(1);
    expect(container.querySelector("aside, nav, [role=navigation], [role=complementary], [role=banner]")).toBeNull();
    expect(screen.getByRole("img", { name: /JARVIS: Working/ })).toBeTruthy();
  });
});

describe("test_design_system_002_accessibility", () => {
  it.each([
    ["idle", {}],
    ["working", { tasks: [task("t1", "RUNNING")] }],
    ["a problem", { incidents: [{ id: "i", kind: "worker.crash", detail: "", at: 0 }] }],
    ["waiting for a decision", { approvals: [approval()] }],
  ])("%s has no automated accessibility violations", async (_n, over) => {
    const { container } = setup(over);
    expect(await audit(container)).toEqual([]);
  });

  it("the activity tray, its buttons and an offline link also pass", async () => {
    const { container, user } = setup({ tasks: [task("t1", "RUNNING"), task("t2", "DONE", "autonomous")] }, "reconnecting");
    await user.click(screen.getByRole("button", { name: /Activity/ }));
    expect(await audit(container)).toEqual([]);
    expect(screen.getByText(/started by JARVIS/)).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Reconnecting to the core");
  });

  it("every control has an accessible name and the state is spoken, not only colored", () => {
    setup({ tasks: [task("t1", "RUNNING")], incidents: [{ id: "i", kind: "k", detail: "", at: 0 }] });
    expect(screen.getByRole("alert").textContent).toBe("1 problem needs attention");
    for (const b of screen.getAllByRole("button")) expect((b.textContent ?? "").trim() || b.getAttribute("aria-label")).toBeTruthy();
  });
});

describe("test_ux_003_keyboard_only", () => {
  it("opens the activity list and cancels a task with the keyboard alone", async () => {
    const { user, onCancel } = setup({ tasks: [task("abcdef12-0000", "RUNNING"), task("zzzzzzzz-1", "DONE")] });
    await user.tab();
    expect(document.activeElement?.textContent).toMatch(/Activity/);
    await user.keyboard("{Enter}");
    await user.tab();
    expect((document.activeElement as HTMLElement).getAttribute("aria-label")).toBe("Cancel task abcdef12");
    await user.keyboard("{Enter}");
    expect(onCancel).toHaveBeenCalledWith("abcdef12-0000");
    expect(screen.queryByRole("button", { name: /Cancel task zzzzzzzz/ })).toBeNull(); // finished tasks have no cancel
  });

  it("a decision dialog shows exactly what would run and starts on the safe choice", async () => {
    setup({ approvals: [approval("a1", { target: "/data/old.txt" })] });
    const d = screen.getByRole("alertdialog", { name: "Approve this action?" });
    const text = d.textContent ?? "";
    for (const part of ["tool.delete", "/data/old.txt", "Run tool.delete on the target shown", "high risk (R3)", "min"]) expect(text).toContain(part);
    expect(document.activeElement).toBe(within(d).getByRole("button", { name: "Deny" }));
  });

  it("approve: Tab to Approve, Enter", async () => {
    const { user, onDecide } = setup({ approvals: [approval("a1")] });
    await user.tab();
    expect(document.activeElement?.textContent).toBe("Approve");
    await user.keyboard("{Enter}");
    expect(onDecide).toHaveBeenCalledWith("a1", true);
  });

  it("deny: Enter on the first control, and Escape also means no", async () => {
    const a = setup({ approvals: [approval("a1")] });
    await a.user.keyboard("{Enter}");
    expect(a.onDecide).toHaveBeenCalledWith("a1", false);
    a.unmount();
    const b = setup({ approvals: [approval("a2")] });
    await b.user.keyboard("{Escape}");
    expect(b.onDecide).toHaveBeenCalledWith("a2", false);
    expect(b.onDecide).not.toHaveBeenCalledWith("a2", true);
  });

  it("focus cannot leave the dialog and wraps in both directions", async () => {
    const { user } = setup({ approvals: [approval("a1")] });
    const d = screen.getByRole("alertdialog");
    for (let i = 0; i < 5; i++) { await user.tab(); expect(d.contains(document.activeElement)).toBe(true); }
    await user.tab({ shift: true });
    expect(d.contains(document.activeElement)).toBe(true);
    await user.tab({ shift: true });
    await user.tab({ shift: true });
    expect(d.contains(document.activeElement)).toBe(true);
  });

  it("an expired request cannot be approved, only denied", async () => {
    const { user, onDecide } = setup({ approvals: [approval("a1", { expires_at: NOW - 1 })] });
    const ok = screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement;
    expect(ok.disabled).toBe(true);
    expect(screen.getByText("expired")).toBeTruthy();
    await user.click(ok);
    expect(onDecide).not.toHaveBeenCalled();
  });

  it("hostile text from the core is shown as text, never as markup", () => {
    setup({ approvals: [approval("a1", { target: "<img src=x onerror=alert(1)>", summary: "<script>alert(1)</script>" })] });
    const d = screen.getByRole("alertdialog");
    expect(d.querySelector("img, script")).toBeNull();
    expect(d.textContent).toContain("<img src=x onerror=alert(1)>");
  });
});

describe("test_design_system_003_the_screen_carries_the_mood", () => {
  it.each([
    ["idle", {}, "idle"],
    ["working", { tasks: [task("t1", "RUNNING")] }, "working"],
    ["waiting for a decision", { approvals: [approval()] }, "attention"],
    ["a problem", { incidents: [{ id: "i", kind: "worker.crash", detail: "", at: 0 }] }, "error"],
  ])("%s sets data-mood=%s on the main region so the whole screen can be tinted by state", (_n, over, mood) => {
    const { container } = setup(over);
    expect(container.querySelector("main")?.getAttribute("data-mood")).toBe(mood);
  });
});
