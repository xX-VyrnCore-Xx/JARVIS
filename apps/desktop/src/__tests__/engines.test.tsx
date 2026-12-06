import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

/** Opens the Control Center on one page (one page per section; the address names it). */
function at(id: string) { window.location.hash = `#sec-${id}`; }

function setup(core: FakeCore) {
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

describe("TEST-UX-903 the owner sees the knowledge and tool engines and can sync and search", () => {
  it("says they are off and why, and offers no action", async () => {
    at("knowledge");
    setup(new FakeCore());
    const k = within(await screen.findByRole("region", { name: "Knowledge" }));
    expect(k.getByText(/knowledge is off/)).toBeTruthy();
    expect(k.queryByRole("button", { name: "Sync now" })).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Tools" }));
    expect(within(await screen.findByRole("region", { name: "Tools" })).getByText(/tools are off/)).toBeTruthy();
  });

  describe("offline voice model controls", () => {
    it("explains local recognition and requests the pinned Whisper model through approval", async () => {
      at("voice");
      const core = new FakeCore();
      const { container } = setup(core);
      const voice = within(await screen.findByRole("region", { name: "Voice" }));
      expect(voice.getByRole("status").textContent).toContain("Offline speech recognition is not installed.");
      expect(voice.getByText(/runs locally with Whisper\.cpp/)).toBeTruthy();
      expect(voice.getByText(/Raw audio is not sent or saved/)).toBeTruthy();
      expect(voice.getByText(/recognized text follows its cloud and privacy policy/)).toBeTruthy();
      const row = voice.getByText(/Whisper\.cpp multilingual tiny/).closest("li");
      expect(row).toBeTruthy();
      await userEvent.click(within(row as HTMLElement).getByRole("button", { name: "Download" }));
      expect(core.modelRequests).toEqual(["whisper-tiny-q5_1"]);
      expect((await axe.run(container)).violations).toEqual([]);
    });
  });

  it("syncs on request, searches and shows a passage as plain text, never as markup", async () => {
    at("knowledge");
    const core = new FakeCore();
    core.knowledgeNow = { enabled: true, folders: ["/Users/o/Notes"], chunks: 0 };
    core.passages = [{ chunk_id: "c1", path: "/Users/o/Notes/a.md", text: "<img src=x onerror=alert(1)> led by Marta", score: 1, untrusted: true }];
    const { container } = setup(core);
    const k = within(await screen.findByRole("region", { name: "Knowledge" }));
    expect(await k.findByText(/0 passages indexed from 1 folder/)).toBeTruthy();
    await userEvent.click(k.getByRole("button", { name: "Sync now" }));
    expect(core.syncs).toBe(1);
    expect(await k.findByText(/2 passages indexed/)).toBeTruthy();
    await userEvent.type(k.getByLabelText("Search files"), "Marta");
    await userEvent.click(k.getByRole("button", { name: "Find" }));
    expect(await k.findByText(/<img src=x onerror=alert\(1\)> led by Marta/)).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(core.knowledgeQueries).toEqual(["Marta"]);
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("lists the catalog with honest statuses and the recent calls with their outcome, without any way to run a tool", async () => {
    at("tools");
    const core = new FakeCore();
    core.toolsNow = { enabled: true, folders: ["/Users/o/Work"], tools: [
      { id: "fs.list", version: "1.0.0", risk: "R0", effects: "read", status: "implemented" },
      { id: "shell.run", version: "1.0.0", risk: "R3", effects: "write", status: "planned" } ] };
    core.audit = [{ at: 2, actor: "owner", tool: "shell.run", target: "", outcome: "refused", code: "CAPABILITY_UNAVAILABLE" },
      { at: 1, actor: "owner", tool: "fs.list", target: "/Users/o/Work", outcome: "allowed", code: "OK" }];
    const { container } = setup(core);
    const t = within(await screen.findByRole("region", { name: "Tools" }));
    expect(await t.findByText(/1 of 2 tools can run/)).toBeTruthy();
    expect(within(t.getByRole("table", { name: "Tool catalog" })).getByText("planned")).toBeTruthy();
    const rows = within(t.getByRole("table", { name: "Recent tool calls" }));
    expect(rows.getByText("refused (CAPABILITY_UNAVAILABLE)")).toBeTruthy();
    expect(rows.getByText("allowed")).toBeTruthy();
    expect(t.queryByRole("button")).toBeNull();
    expect((await axe.run(container)).violations).toEqual([]);
  });
});
