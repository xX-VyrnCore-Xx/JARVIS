import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { StaticAvatar } from "../avatar/Static";
import type { AvatarState } from "../avatar/machine";

const STATES: AvatarState[] = ["idle", "listening", "thinking", "speaking", "working", "error"];

describe("TEST-AVATAR-004 the avatar is a detailed, animated reactor core", () => {
  it.each(STATES)("draws every layer in the %s state, carries no text and is hidden from assistive technology", (state) => {
    const { container } = render(<StaticAvatar state={state} />);
    const svg = container.querySelector("svg")!;
    expect(svg.getAttribute("data-avatar")).toBe("static");
    expect(svg.getAttribute("aria-hidden")).toBe("true");
    expect(svg.classList.contains(`reactor-${state}`)).toBe(true);
    expect(svg.textContent).toBe("");
    expect(svg.querySelectorAll(".av-ticks line")).toHaveLength(72);
    expect(svg.querySelectorAll(".av-arcs path")).toHaveLength(3);
    expect(svg.querySelectorAll(".av-bars line")).toHaveLength(36);
    expect(svg.querySelectorAll(".av-orbit")).toHaveLength(3);
    for (const layer of [".av-halo", ".av-segments", ".av-frame", ".av-sweep", ".av-wave-1", ".av-wave-2", ".av-core", ".av-core-in"]) expect(svg.querySelector(layer), layer).not.toBeNull();
  });

  it("moves faster the busier the state is, and every animation stops under reduced motion", () => {
    const css = readFileSync(join(process.cwd(), "src/styles.css"), "utf8");
    const speed = (s: string) => Number(new RegExp(`\\.reactor-${s} \\{[^}]*--av: ([0-9.]+)`).exec(css)?.[1]);
    expect(speed("working")).toBeGreaterThan(speed("thinking"));
    expect(speed("thinking")).toBeGreaterThan(speed("speaking"));
    expect(speed("speaking")).toBeGreaterThan(speed("listening"));
    expect(speed("listening")).toBeGreaterThan(1);
    expect(css).toMatch(/:root\[data-motion="reduced"\] \.reactor \* \{ animation: none !important; \}/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{ \.reactor \* \{ animation: none !important; \} \}/);
    expect(css).toMatch(/\.reactor-error \{[^}]*--av-color: var\(--c-danger\)/);
  });
});
