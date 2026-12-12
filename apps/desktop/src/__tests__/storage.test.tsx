import { describe, expect, it } from "vitest";
import { render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { sizeWords } from "../screens/Storage";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function setup(core: FakeCore) {
  window.location.hash = "#sec-storage";
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

describe("TEST-UX-907 the owner clears safe things from the Control Center (ADR-047)", () => {
  it("writes sizes in words", () => {
    expect([sizeWords(12), sizeWords(2_500), sizeWords(2_500_000), sizeWords(63_228_098), sizeWords(3_100_000_000)]).toEqual(["12 B", "3 KB", "2.5 MB", "63 MB", "3.1 GB"]);
  });

  it("shows each item with its size, asks before clearing, and tells what was freed", async () => {
    const core = new FakeCore();
    const { container } = setup(core);
    const s = within(await screen.findByRole("region", { name: "Storage" }));
    expect(await s.findByText("Unfinished downloads")).toBeTruthy();
    expect(s.getByText("2.5 MB")).toBeTruthy();
    expect((s.getAllByRole("button", { name: "Nothing to clear" })[0] as HTMLButtonElement).disabled).toBe(true);
    await userEvent.click(s.getAllByRole("button", { name: "Clear" })[0]);
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Keep it" }));
    expect(core.storageCleared).toEqual([]);
    await userEvent.click(s.getAllByRole("button", { name: "Clear" })[0]);
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Clear" }));
    await waitFor(() => expect(core.storageCleared).toEqual(["downloads"]));
    expect(await screen.findByText(/Cleared unfinished downloads: 2.5 MB freed/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("lets the owner remove an installed voice model after confirming", async () => {
    const core = new FakeCore();
    setup(core);
    const s = within(await screen.findByRole("region", { name: "Storage" }));
    await userEvent.click(await s.findByRole("button", { name: /Remove Italian voice: Paola/ }));
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(core.modelRemovals).toEqual(["voice-it-paola"]));
  });

  it("TEST-UX-910 what one page said does not follow the owner to the next page", async () => {
    const core = new FakeCore();
    setup(core);
    const s = within(await screen.findByRole("region", { name: "Storage" }));
    await userEvent.click((await s.findAllByRole("button", { name: "Clear" }))[0]);
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Clear" }));
    expect(await screen.findByText(/freed/)).toBeTruthy();
    window.location.hash = "#sec-memory";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    await waitFor(() => expect(screen.queryByText(/freed/)).toBeNull());
  });
});
