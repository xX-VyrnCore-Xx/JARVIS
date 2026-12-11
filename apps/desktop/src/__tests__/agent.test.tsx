import { describe, expect, it } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { Agent } from "../screens/Agent";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";
import type { AgentRun } from "../core/types";

const run = (over: Partial<AgentRun> = {}): AgentRun => ({ running: false, role: "researcher", goal: "Find the budget", steps: [], ending: "done", reason: "done", answer: "The budget is 42.", ...over });

describe("TEST-UX-907 the owner delegates a goal to an agent and watches it (ADR-037)", () => {
  it("needs the cloud model, and starts only with a goal", async () => {
    const core = new FakeCore();
    core.agentNow = { ...core.agentNow, cloud: false };
    render(<Agent bridge={core} />);
    expect(await screen.findByText(/cloud model is not set up/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Start" }).hasAttribute("disabled")).toBe(true);
  });

  it("sends the role and the goal once and says changes wait in Approvals", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    await userEvent.selectOptions(await screen.findByLabelText("Role"), "researcher");
    expect(screen.getByRole("button", { name: "Start" }).hasAttribute("disabled")).toBe(true);
    await userEvent.type(screen.getByLabelText("Goal"), "Find the budget");
    await userEvent.click(screen.getByRole("button", { name: "Start" }));
    expect(core.agentCalls).toEqual(["start researcher: Find the budget"]);
    expect(await screen.findByText(/wait for you in Approvals/)).toBeTruthy();
  });

  it("shows each step as plain text, what was kept from the cloud, and the answer", async () => {
    const core = new FakeCore();
    core.agentNow = { ...core.agentNow, run: run({ steps: [
      { n: 1, tool: "fs.read", target: "/w/a.txt", outcome: "ok", withheld: true, shown: "hello <b>bold</b>\n<script>alert(1)</script>" },
      { n: 2, by: "researcher", tool: "file.create", target: "/w/b.txt", outcome: "declined", withheld: false, shown: "the owner declined this request" },
    ] }) };
    render(<Agent bridge={core} />);
    const r = within(await screen.findByLabelText("Run"));
    expect(r.getByText("Finished:", { exact: false })).toBeTruthy();
    expect(r.getByText(/kept from the cloud model/)).toBeTruthy();
    expect(r.getByText(/declined/, { selector: "li" })).toBeTruthy();
    expect(r.getByText("researcher:")).toBeTruthy();
    const pre = r.getByText(/hello <b>bold<\/b>/);
    expect(pre.tagName).toBe("PRE");
    expect(r.getByLabelText("Steps").querySelector("b, script")).toBeNull();
    expect(r.getByText("The budget is 42.")).toBeTruthy();
  });

  it("offers Stop while it works, follows the run, and explains an early end", async () => {
    const core = new FakeCore();
    core.agentNow = { ...core.agentNow, run: run({ running: true, ending: null, reason: null, answer: null }) };
    render(<Agent bridge={core} pollMs={20} />);
    await userEvent.click(await screen.findByRole("button", { name: "Stop" }));
    expect(core.agentCalls).toEqual(["stop"]);
    core.agentNow = { ...core.agentNow, run: run({ ending: "failed", reason: "step limit", answer: null }) };
    expect(await screen.findByText("step limit")).toBeTruthy();
    expect(screen.getByText(/Ended early/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("has no accessibility violations", async () => {
    const core = new FakeCore();
    core.agentNow = { ...core.agentNow, run: run({ steps: [{ n: 1, tool: "fs.list", target: "/w", outcome: "ok", withheld: false, shown: "a" }] }) };
    const { container } = render(<Agent bridge={core} />);
    await screen.findByLabelText("Run");
    const r = await axe.run(container, { rules: { "color-contrast": { enabled: false } } });
    expect(r.violations.map((v) => v.id)).toEqual([]);
  });

  it("is reachable from the Control Center", async () => {
    window.location.hash = "#sec-agent";
    render(<ControlCenter bridge={new FakeCore()} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
    expect(await screen.findByRole("region", { name: "Agent" })).toBeTruthy();
  });

  it("lists the allowed web hosts, asks for approval to add one and removes one at once", async () => {
    const core = new FakeCore();
    core.toolsNow = { ...core.toolsNow, web_hosts: ["docs.rs"] };
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Web pages"));
    expect(await box.findByText("docs.rs")).toBeTruthy();
    await userEvent.type(box.getByLabelText(/Host to allow/), "example.com");
    await userEvent.click(box.getByRole("button", { name: "Allow host" }));
    expect(core.webCalls).toEqual([["example.com", true]]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    await userEvent.click(box.getByRole("button", { name: "Remove docs.rs" }));
    expect(core.webCalls[1]).toEqual(["docs.rs", false]);
    await waitFor(() => expect(box.queryByText("docs.rs")).toBeNull());
  });

  it("keeps screen text from the cloud model by default and asks for approval to allow it", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Screen"));
    const check = box.getByLabelText("Screen text may be sent to the cloud model") as HTMLInputElement;
    expect(check.checked).toBe(false);
    await userEvent.click(check);
    expect(core.screenCalls).toEqual([true]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(check.checked).toBe(false);
  });

  it("keeps memory from the cloud model by default and asks for approval to allow it", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Memory"));
    const check = box.getByLabelText("Memory may be sent to the cloud model") as HTMLInputElement;
    expect(check.checked).toBe(false);
    await userEvent.click(check);
    expect(core.memoryCalls).toEqual([true]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(check.checked).toBe(false);
  });

  it("keeps calendar events from the cloud model by default and asks for approval to allow it", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Calendar"));
    const check = box.getByLabelText("Calendar events may be sent to the cloud model") as HTMLInputElement;
    expect(check.checked).toBe(false);
    await userEvent.click(check);
    expect(core.calendarCalls).toEqual([true]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(check.checked).toBe(false);
  });

  it("keeps mail from the cloud model by default and asks for approval to allow it", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Mail"));
    const check = box.getByLabelText("Mail may be sent to the cloud model") as HTMLInputElement;
    expect(check.checked).toBe(false);
    await userEvent.click(check);
    expect(core.mailCalls).toEqual([true]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(check.checked).toBe(false);
  });

  it("lists the skills and runs one with its fields", async () => {
    const core = new FakeCore();
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Skills"));
    await userEvent.type(await box.findByLabelText("Summarise a folder: folder"), "/Users/me/Docs");
    await userEvent.click(box.getByRole("button", { name: "Run skill Summarise a folder" }));
    expect(core.skillCalls).toEqual([["summarise-folder", { folder: "/Users/me/Docs" }]]);
    expect(await screen.findByText(/Started\./)).toBeTruthy();
  });

  it("lists open reminders and lets the owner mark one done", async () => {
    const core = new FakeCore();
    core.toolsNow = { ...core.toolsNow, reminders: [{ id: "rem-1", due: 1_800_000_000_000, text: "Call the dentist" }] };
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Reminders"));
    expect(await box.findByText(/Call the dentist/)).toBeTruthy();
    await userEvent.click(box.getByRole("button", { name: "Mark done: Call the dentist" }));
    expect(core.doneCalls).toEqual(["rem-1"]);
    expect(await box.findByText("No open reminders.")).toBeTruthy();
  });

  it("lets the owner add a program an agent never looks at (at once) and asks before taking one off", async () => {
    const core = new FakeCore();
    core.toolsNow = { ...core.toolsNow, ui_denied: ["notepad"] };
    render(<Agent bridge={core} />);
    const box = within(await screen.findByLabelText("Programs never looked at"));
    expect(await box.findByText("notepad")).toBeTruthy();
    await userEvent.type(box.getByLabelText(/Program to add/), "calc");
    await userEvent.click(box.getByRole("button", { name: "Never look at this program" }));
    expect(core.denyCalls).toEqual([["calc", true]]);
    expect(await box.findByText("calc")).toBeTruthy();
    await userEvent.click(box.getByRole("button", { name: "Allow notepad again" }));
    expect(core.denyCalls[1]).toEqual(["notepad", false]);
    expect(await screen.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(box.getByText("notepad")).toBeTruthy();
  });
});
