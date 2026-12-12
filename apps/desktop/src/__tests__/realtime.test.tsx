import { afterEach, describe, expect, it, vi } from "vitest";
import { render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function setup(core: FakeCore) {
  window.location.hash = "#sec-realtime";
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}
afterEach(() => { vi.unstubAllGlobals(); });

describe("TEST-UX-912 live facts are off until the owner gives a place and switches them on (ADR-048)", () => {
  it("cannot be switched on without a place, takes the device's place rounded, and can forget it", async () => {
    vi.stubGlobal("navigator", { ...navigator, geolocation: { getCurrentPosition: (ok: (p: unknown) => void) => ok({ coords: { latitude: 45.4642, longitude: 9.19 } }) } });
    const core = new FakeCore();
    const { container } = setup(core);
    const s = within(await screen.findByRole("region", { name: "Live facts" }));
    const sw = await s.findByRole("checkbox", { name: "Give JARVIS my place and the weather" });
    expect((sw as HTMLInputElement).disabled).toBe(true);
    await userEvent.click(s.getByRole("button", { name: "Use my device's location" }));
    await waitFor(() => expect(core.realtimeNow.has_place).toBe(true));
    expect([core.realtimeNow.lat, core.realtimeNow.lon]).toEqual([45.5, 9.2]);
    await waitFor(() => expect((s.getByRole("checkbox", { name: "Give JARVIS my place and the weather" }) as HTMLInputElement).disabled).toBe(false));
    expect(core.realtimeNow.on).toBe(false);
    await userEvent.click(s.getByRole("checkbox", { name: "Give JARVIS my place and the weather" }));
    await waitFor(() => expect(core.realtimeNow.on).toBe(true));
    await userEvent.click(s.getByRole("button", { name: "Forget my place" }));
    await waitFor(() => expect(core.realtimeNow).toMatchObject({ on: false, has_place: false }));
    const v = await axe.run(container as HTMLElement, { rules: { "color-contrast": { enabled: false } } });
    expect(v.violations).toEqual([]);
  });

  it("says in words when the device refuses the location", async () => {
    vi.stubGlobal("navigator", { ...navigator, geolocation: { getCurrentPosition: (_: unknown, bad: (e: { code: number }) => void) => bad({ code: 1 }) } });
    setup(new FakeCore());
    const s = within(await screen.findByRole("region", { name: "Live facts" }));
    await userEvent.click(await s.findByRole("button", { name: "Use my device's location" }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/Location was refused/);
  });
});
