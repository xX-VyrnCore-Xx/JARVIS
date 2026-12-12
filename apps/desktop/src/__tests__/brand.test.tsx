import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

describe("TEST-UX-902 the dashboard has one navigation, and the app has its own identity", () => {
  it("every entry of the side navigation opens its own page, only that page is shown, and each page passes the accessibility check", async () => {
    window.location.hash = "";
    const { container } = render(<ControlCenter bridge={new FakeCore()} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
    const nav = within(screen.getByRole("navigation", { name: "Sections" }));
    const links = nav.getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual(["Overview", "Running work", "Memory", "Knowledge", "Learning", "Autonomy", "Tools", "Files", "Commands", "Delegate", "Workflows", "Agents", "Cloud AI", "AI analytics", "API keys", "Connections", "Devices", "Voice", "Live facts", "Updates", "Storage", "Emergency"]);
    for (const l of links) {
      await userEvent.click(l);
      const id = l.getAttribute("href")!.slice(1);
      expect(l.getAttribute("aria-current")).toBe("page");
      expect(container.querySelectorAll("[id^='sec-']")).toHaveLength(1); // one page at a time
      expect(container.querySelector(`#${id}`)).not.toBeNull();
      expect((await axe.run(container)).violations).toEqual([]);
    }
  }, 30_000);

  it("the icon is a real 1024-pixel RGBA image, the bundle lists every size", () => {
    const dir = join(process.cwd(), "src-tauri/icons");
    const png = readFileSync(join(dir, "icon.png"));
    expect(png.subarray(1, 4).toString()).toBe("PNG");
    expect([png.readUInt32BE(16), png.readUInt32BE(20), png[25]]).toEqual([1024, 1024, 6]); // width, height, colour type RGBA
    expect(png.length).toBeGreaterThan(50_000); // not the blank square of before
    expect(readFileSync(join(dir, "icon.icns")).subarray(0, 4).toString()).toBe("icns");
    const conf = JSON.parse(readFileSync(join(process.cwd(), "src-tauri/tauri.conf.json"), "utf8"));
    for (const f of conf.bundle.icon as string[]) expect(existsSync(join(process.cwd(), "src-tauri", f))).toBe(true);
  });
});
