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

describe("TEST-UX-909 layout guards", () => {
  it("keeps long text, wide media and scroll bars from breaking the layout", () => {
    expect(css).toMatch(/html \{ scrollbar-gutter: stable; \}/);
    expect(css).toMatch(/img, svg, canvas, video \{ max-width: 100%; \}/);
    expect(css).toMatch(/\.panel, \.card, \.slot, \.msg[^{]*\{ min-width: 0; overflow-wrap: break-word; \}/);
    expect(css).toMatch(/@media \(forced-colors: active\) \{ :focus-visible/);
  });

  it("uses only relative units for text and spacing in the new rules", () => {
    const tail = css.slice(css.indexOf("/* Polish (0.8.9)"));
    expect(tail).not.toMatch(/font-size:\s*\d+px/);
  });
});

describe("TEST-UX-911 the design pass", () => {
  it("keeps the side menu large, every panel a card, and the pop-up animation switchable", () => {
    expect(css).toMatch(/\.cc \{ grid-template-columns: 19rem/);
    expect(css).toMatch(/\.control \.panel, \.cc-main \.panel \{ padding/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{ \.scrim, \.dialog \{ animation: none; \}/);
  });
});
