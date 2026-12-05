import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

describe("TEST-UX-902 the dashboard has one navigation, and the app has its own identity", () => {
  it("every entry of the side navigation points at a section that exists, and the page passes the accessibility check", async () => {
    const { container } = render(<ControlCenter bridge={new FakeCore()} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
    await screen.findByText(/Nothing is stored/);
    const links = within(screen.getByRole("navigation", { name: "Sections" })).getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual(["Overview", "Autonomy", "Running work", "Memory", "Knowledge", "Tools", "Workflows", "Agents", "Learning", "Devices", "Cloud AI", "API keys", "Connections", "Emergency"]);
    for (const l of links) expect(container.querySelector(l.getAttribute("href")!)).not.toBeNull();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("the icon is a real 1024-pixel RGBA image, the bundle lists every size, and the disk image has its own background", () => {
    const dir = join(process.cwd(), "src-tauri/icons");
    const png = readFileSync(join(dir, "icon.png"));
    expect(png.subarray(1, 4).toString()).toBe("PNG");
    expect([png.readUInt32BE(16), png.readUInt32BE(20), png[25]]).toEqual([1024, 1024, 6]); // width, height, colour type RGBA
    expect(png.length).toBeGreaterThan(50_000); // not the blank square of before
    expect(readFileSync(join(dir, "icon.icns")).subarray(0, 4).toString()).toBe("icns");
    const conf = JSON.parse(readFileSync(join(process.cwd(), "src-tauri/tauri.conf.json"), "utf8"));
    for (const f of conf.bundle.icon as string[]) expect(existsSync(join(process.cwd(), "src-tauri", f))).toBe(true);
    for (const f of ["background.png", "background@2x.png", "VolumeIcon.icns"]) expect(existsSync(join(process.cwd(), "../../assets/dmg", f))).toBe(true);
  });
});
