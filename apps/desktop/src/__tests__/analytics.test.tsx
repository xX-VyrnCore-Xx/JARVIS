import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { usd } from "../screens/Analytics";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function open(core: FakeCore) {
  window.location.hash = "#sec-analytics";
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

describe("AI analytics", () => {
  it("formats dollars so a small use never shows as free", () => {
    expect(usd(0)).toBe("$0.00");
    expect(usd(1_234_567)).toBe("$1.23");
    expect(usd(600)).toBe("$0.0006");
    expect(usd(1_050_000_000)).toBe("$1,050.00");
  });

  it("shows the use, the cost at each Claude model and the 30 day projection", async () => {
    const { container } = open(new FakeCore());
    const a = within(await screen.findByRole("region", { name: "AI analytics" }));
    const use = within(await a.findByRole("table", { name: "Use by period" }));
    expect(use.getByText("1,000,000")).toBeTruthy();
    const month = within(a.getByRole("table", { name: "This month at each Claude model" }));
    expect(month.getByText("Claude Sonnet 5.5")).toBeTruthy();
    expect(a.getByText(/about/)).toBeTruthy();
    expect(a.getByText("$1,050.00", { selector: "strong" })).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("saves a monthly budget and refuses a bad one", async () => {
    const core = new FakeCore();
    open(core);
    const a = within(await screen.findByRole("region", { name: "AI analytics" }));
    const box = await a.findByLabelText("Monthly budget in USD");
    await userEvent.type(box, "50");
    await userEvent.click(a.getByRole("button", { name: "Save budget" }));
    expect(core.budgetUsdNow).toBe(50);
    await userEvent.clear(box);
    await userEvent.type(box, "abc");
    await userEvent.click(a.getByRole("button", { name: "Save budget" }));
    expect(await a.findByText("The budget is an amount in USD, 0 or more.")).toBeTruthy();
    expect(core.budgetUsdNow).toBe(50);
  });
});
