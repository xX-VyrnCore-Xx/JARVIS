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
      { id: "dot-1", at: 1_800_000_000_000, kind: "suggestion", title: "Meeting <b>at 9</b>", body: "line one\nline two", sources: ["calendar"] },
      { id: "dot-2", at: 1_800_000_100_000, kind: "reminder", title: "Call Ann", body: "", sources: [] },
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
});
