import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function at(id: string) { window.location.hash = `#sec-${id}`; }
function setup(core: FakeCore) {
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}
function withFolder() {
  const core = new FakeCore();
  core.toolsNow = { enabled: true, folders: ["C:\\Users\\o\\Work"], owner_folders: ["C:\\Users\\o\\Work"], tools: [] };
  return core;
}

describe("TEST-UX-906 the owner asks JARVIS to run a program (ADR-036)", () => {
  it("needs an allowed folder first", async () => {
    at("commands");
    setup(new FakeCore());
    const c = within(await screen.findByRole("region", { name: "Commands" }));
    expect(await c.findByText(/No folder is allowed yet/)).toBeTruthy();
    expect(c.queryByRole("button", { name: "Ask to run" })).toBeNull();
  });

  it("only asks: the exact command is sent once and the owner is told it waits in Approvals", async () => {
    at("commands");
    const core = withFolder();
    setup(core);
    const c = within(await screen.findByRole("region", { name: "Commands" }));
    expect(c.getByRole("button", { name: "Ask to run" }).hasAttribute("disabled")).toBe(true);
    await userEvent.type(c.getByLabelText("Program"), "cmd");
    await userEvent.type(c.getByLabelText("Arguments (one per line)"), "/c{enter}dir");
    await userEvent.click(c.getByLabelText("May change files in the working folder"));
    await userEvent.click(c.getByRole("button", { name: "Ask to run" }));
    expect(core.commandRequests).toEqual([{ program: "cmd", args: ["/c", "dir"], cwd: "C:\\Users\\o\\Work", timeout_s: 30, write: true }]);
    expect(await c.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect(c.getByText(/\[\/c\] \[dir\]/)).toBeTruthy();
  });

  it("says so when there is no result yet, then shows the output as plain text", async () => {
    at("commands");
    const core = withFolder();
    setup(core);
    const c = within(await screen.findByRole("region", { name: "Commands" }));
    await userEvent.type(c.getByLabelText("Program"), "cmd");
    await userEvent.click(c.getByRole("button", { name: "Ask to run" }));
    await userEvent.click(await c.findByRole("button", { name: "Show the result" }));
    expect(await c.findByText(/approve the command in Approvals first/)).toBeTruthy();
    core.commandOutput = { state: "done", status: 0, stdout: "hello <b>bold</b>\n<script>alert(1)</script>", stderr: "", ms: 12 };
    await userEvent.click(c.getByRole("button", { name: "Show the result" }));
    expect(await c.findByText(/Finished with code 0 in 12 ms/)).toBeTruthy();
    const out = c.getByText(/hello <b>bold<\/b>/);
    expect(out.tagName).toBe("PRE");
    expect(c.getByLabelText("Result").querySelector("b, script")).toBeNull();
  });

  it("reports a refusal from the core and a run that did not start", async () => {
    at("commands");
    const core = withFolder();
    core.requestCommand = async () => { throw new Error("refused"); };
    setup(core);
    const c = within(await screen.findByRole("region", { name: "Commands" }));
    await userEvent.type(c.getByLabelText("Program"), "format");
    await userEvent.click(c.getByRole("button", { name: "Ask to run" }));
    expect(await c.findByText(/The core refused that command/)).toBeTruthy();
  });

  it("has no accessibility violations", async () => {
    at("commands");
    const core = withFolder();
    const { container } = setup(core);
    await screen.findByRole("region", { name: "Commands" });
    const r = await axe.run(container, { rules: { "color-contrast": { enabled: false } } });
    expect(r.violations.map((v) => v.id)).toEqual([]);
  });
});
