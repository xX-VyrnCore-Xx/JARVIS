import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function open(core: FakeCore) {
  window.location.hash = "#sec-dot";
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

describe("Dot inbox (ADR-044)", () => {
  it("says when nothing is waiting", async () => {
    const { container } = open(new FakeCore());
    const d = within(await screen.findByRole("region", { name: "Dot inbox" }));
    expect(await d.findByText("Nothing is waiting for you.")).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("shows notes as plain text and dismisses one on request", async () => {
    const core = new FakeCore();
    core.dotNow = [
      { id: "dot-1", at: 1_800_000_000_000, kind: "suggestion", title: "Meeting <b>at 9</b>", body: "line one\nline two", sources: ["calendar"], proposal: null },
      { id: "dot-2", at: 1_800_000_100_000, kind: "reminder", title: "Call Ann", body: "", sources: [], proposal: null },
    ];
    const { container } = open(core);
    const d = within(await screen.findByRole("region", { name: "Dot inbox" }));
    expect(await d.findByText("Meeting <b>at 9</b>")).toBeTruthy();
    expect(container.querySelector("b")).toBeNull();
    expect(d.getByText(/from calendar/)).toBeTruthy();
    expect(d.getByText("Suggestion")).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
    await userEvent.click(d.getByRole("button", { name: "Dismiss: Call Ann" }));
    expect(core.dismissCalls).toEqual(["dot-2"]);
    expect(await d.findByText("Meeting <b>at 9</b>")).toBeTruthy();
    expect(d.queryByText("Call Ann")).toBeNull();
  });

  it("lets the owner rename Dot", async () => {
    const core = new FakeCore();
    const { container } = open(core);
    const d = within(await screen.findByRole("region", { name: "Dot inbox" }));
    const box = await d.findByLabelText("Name");
    await userEvent.clear(box);
    await userEvent.type(box, "Friday");
    await userEvent.click(d.getByRole("button", { name: "Save name" }));
    expect(core.dotNameNow).toBe("Friday");
    expect(await d.findByText(/Friday looks only at what you allow/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("lets the owner allow safe things to be done by itself, off by default, and shows what was done", async () => {
    const core = new FakeCore();
    core.dotNow = [{ id: "dot-9", at: 1_800_000_000_000, kind: "done", title: "Done for you", body: "Call Anna.\nDone for you: Set a reminder", sources: ["mail"], proposal: null }];
    const { container } = open(core);
    const d = within(await screen.findByRole("region", { name: "Dot inbox" }));
    const box = (await d.findByLabelText(/do safe things by itself/)) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(d.getByText("Done")).toBeTruthy();
    await userEvent.click(box);
    expect(core.autonomyNow).toBe(true);
    expect(await d.findByText(/up to 10 a day/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("offers a proposed action as a button that only asks for approval", async () => {
    const core = new FakeCore();
    core.dotNow = [{ id: "dot-3", at: 1_800_000_000_000, kind: "suggestion", title: "Dentist", body: "Mentioned twice.", sources: ["mail"], proposal: "Set a reminder for 9:00: \"Call the dentist\"" }];
    const { container } = open(core);
    const d = within(await screen.findByRole("region", { name: "Dot inbox" }));
    expect(await d.findByText(/Call the dentist/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
    await userEvent.click(d.getByRole("button", { name: "Review and approve: Dentist" }));
    expect(core.actCalls).toEqual(["dot-3"]);
    expect(await d.findByText(/Approve it in the approvals list/)).toBeTruthy();
    expect(d.queryByRole("button", { name: "Review and approve: Dentist" })).toBeNull();
  });
});
