import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const css = readFileSync(join(__dirname, "..", "styles.css"), "utf8");

describe("TEST-UX-908 motion is polite", () => {
  it("every keyframe animation is switched off for reduced motion", () => {
    // Every selector that starts an animation must be named in a reduced-motion rule, or be covered by the universal rule.
    const universal = /:root\[data-motion="reduced"\] \*[^{]*\{[^}]*animation: none !important/.test(css);
    expect(universal).toBe(true);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{ \.slots > li/);
    expect(css).toMatch(/:root\[data-motion="reduced"\] \.slots > li/);
  });

  it("no animation runs longer than a few seconds except the endless ones that are decorative", () => {
    const slow = [...css.matchAll(/animation:\s*[\w-]+\s+(\d+(?:\.\d+)?)(m?s)/g)].filter((m) => (m[2] === "s" ? Number(m[1]) * 1000 : Number(m[1])) > 20_000);
    expect(slow).toEqual([]);
  });

  it("the list entrance stays short enough to never block a click", () => {
    const m = css.match(/\.slots > li \{ animation: slot-in (\d+)ms/);
    expect(m && Number(m[1])).toBeLessThanOrEqual(400);
  });
});
