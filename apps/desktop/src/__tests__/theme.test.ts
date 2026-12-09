import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { applyPrefs, COLOR_KEYS, contrast, LAYOUT, MAX_SCALE, MIN_SCALE, parsePrefs, THEMES, type ThemeName } from "../theme";

const names = Object.keys(THEMES) as ThemeName[];

describe("test_design_system_001_themes", () => {
  it("computes contrast the way WCAG defines it", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 1);
    expect(contrast("#ffffff", "#ffffff")).toBe(1);
  });

  it.each(names)("%s keeps text readable on every surface and its controls visible", (n) => {
    const t = THEMES[n];
    const fails: string[] = [];
    for (const fg of ["text", "muted", "danger", "warn", "ok"] as const)
      for (const bg of ["bg", "surface", "raised"] as const)
        if (contrast(t[fg], t[bg]) < 4.5) fails.push(`${fg} on ${bg}`);
    if (contrast(t.onAccent, t.accent) < 4.5) fails.push("onAccent on accent");
    for (const fg of ["accent", "focus", "border"] as const)
      for (const bg of ["bg", "surface"] as const)
        if (contrast(t[fg], t.bg === t[bg] ? t.surface : t[bg]) < 3 && contrast(t[fg], t[bg]) < 3) fails.push(`${fg} on ${bg} (non-text 3:1)`);
    expect(fails).toEqual([]);
  });

  it("themes define exactly the same tokens, all valid colors", () => {
    for (const n of names) {
      expect(Object.keys(THEMES[n]).sort()).toEqual([...COLOR_KEYS].sort());
      for (const k of COLOR_KEYS) expect(THEMES[n][k]).toMatch(/^#[0-9a-f]{6}$/);
    }
  });

  it("switching theme changes colors only: spacing, radius, type and motion are shared", () => {
    const seen = names.map((n) => {
      const root = document.createElement("html");
      applyPrefs(root, { theme: n, textScale: 1, reducedMotion: false, followSystem: false });
      const layout = Object.fromEntries(Object.keys(LAYOUT).map((k) => [k, root.style.getPropertyValue(`--${k}`)]));
      const colors = Object.fromEntries(COLOR_KEYS.map((k) => [k, root.style.getPropertyValue(`--c-${k}`)]));
      return { layout, colors, root };
    });
    for (const s of seen) expect(s.layout).toEqual(seen[0].layout);
    expect(new Set(seen.map((s) => JSON.stringify(s.colors))).size).toBe(names.length);
    expect(seen.map((s) => s.root.dataset.theme)).toEqual(names);
  });

  it("the stylesheet uses tokens and relative units, so a theme or a text scale cannot break the layout", () => {
    const css = readFileSync(join(process.cwd(), "src/styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const rules = css.split("}").slice(1); // everything after the :root fallbacks
    const body = rules.join("}");
    expect(body).not.toMatch(/#[0-9a-fA-F]{3,8}\b/); // no literal colors outside the token block
    expect(body).not.toMatch(/font-size:\s*[\d.]+px/);
    // Only hairlines (1-2 px borders, the 1 px screen-reader clip) may be fixed; sizes and spacing are rem.
    expect(body).not.toMatch(/\b(width|height|min-width|max-width|padding|margin|gap|inset):[^;]*(?<![\d.])([3-9]|\d{2,})(\.\d+)?px/);
  });
});

describe("test_design_system_002_preferences", () => {
  it("clamps and sanitizes stored preferences", () => {
    expect(parsePrefs(null, false)).toEqual({ theme: "dark", textScale: 1, reducedMotion: false, followSystem: false });
    expect(parsePrefs({ theme: "evil", textScale: 99 }, true)).toEqual({ theme: "dark", textScale: MAX_SCALE, reducedMotion: true, followSystem: false });
    expect(parsePrefs({ textScale: 0.1 }, false).textScale).toBe(MIN_SCALE);
    expect(parsePrefs({ textScale: "big", reducedMotion: false }, true)).toEqual({ theme: "dark", textScale: 1, reducedMotion: false, followSystem: false });
    expect(parsePrefs({ textScale: NaN }, false).textScale).toBe(1);
    expect(parsePrefs({ theme: "__proto__" }, false).theme).toBe("dark");
    expect(parsePrefs("junk", false).theme).toBe("dark");
  });

  it("text scale and reduced motion reach the document", () => {
    const root = document.createElement("html");
    applyPrefs(root, { theme: "contrast", textScale: 1.5, reducedMotion: true, followSystem: false });
    expect(root.style.fontSize).toBe("150%");
    expect(root.dataset.motion).toBe("reduced");
    expect(root.style.colorScheme).toBe("dark");
    applyPrefs(root, { theme: "light", textScale: 1, reducedMotion: false, followSystem: false });
    expect(root.dataset.motion).toBe("full");
    expect(root.style.colorScheme).toBe("light");
  });

  it("uses brief page transitions, stops idle scans, and disables all motion for either reduced-motion preference", () => {
    const css = readFileSync(join(process.cwd(), "src/styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(css).toMatch(/\.control > \.panel \{ animation: control-panel-in/);
    expect(css).toMatch(/\.hud-panel::before \{[^}]*animation: hud-scan 1\.2s ease-out 320ms 1 both;/);
    expect(css).not.toMatch(/hud-scan [\d.]+s linear infinite/);
    expect(css).toMatch(/:root\[data-motion="reduced"\] \*,\s*:root\[data-motion="reduced"\] \*::before,\s*:root\[data-motion="reduced"\] \*::after \{[^}]*animation: none !important;[^}]*transition: none !important;/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{\s*:root \{ scroll-behavior: auto !important; \}\s*:root \*, :root \*::before, :root \*::after \{[^}]*animation: none !important;[^}]*transition: none !important;/);
  });
});
