import { describe, expect, it, beforeEach } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { App } from "../App";
import { Appearance } from "../screens/Appearance";
import { effectiveTheme, parsePrefs } from "../theme";
import { FakeCore } from "./fake";

beforeEach(() => { localStorage.clear(); document.documentElement.removeAttribute("data-theme"); document.documentElement.style.fontSize = ""; });

describe("appearance: theme, text size and motion", () => {
  it("follows the system only when asked, and keeps the chosen theme underneath", () => {
    const p = parsePrefs({ theme: "midnight", followSystem: true }, false);
    expect(effectiveTheme(p, true)).toBe("light");
    expect(effectiveTheme(p, false)).toBe("dark");
    expect(effectiveTheme({ ...p, followSystem: false }, true)).toBe("midnight");
  });

  it("changes the theme and the text size at once and remembers both", async () => {
    window.location.hash = "#sec-appearance";
    const user = userEvent.setup();
    render(<App bridge={new FakeCore()} />);
    await user.click(await screen.findByRole("button", { name: /Control Center|Control/ }).catch(() => screen.getByRole("button", { name: /control/i })));
    await user.click(await screen.findByRole("radio", { name: /Light/ }));
    expect(document.documentElement.dataset.theme).toBe("light");
    await user.click(screen.getByRole("button", { name: "Larger text" }));
    expect(document.documentElement.style.fontSize).toBe("110%");
    const saved = JSON.parse(localStorage.getItem("jarvis.prefs") ?? "{}");
    expect(saved).toMatchObject({ theme: "light", textScale: 1.1 });
  });

  it("limits the text size and disables the colour choice while following the system", async () => {
    const seen: unknown[] = [];
    let p = parsePrefs({ textScale: 2 }, false);
    const { rerender } = render(<Appearance prefs={p} onChange={(n) => seen.push(n)} />);
    expect((screen.getByRole("button", { name: "Larger text" }) as HTMLButtonElement).disabled).toBe(true);
    p = parsePrefs({ followSystem: true }, false);
    rerender(<Appearance prefs={p} onChange={(n) => seen.push(n)} />);
    expect(within(screen.getByRole("group", { name: "Colours" })).getAllByRole("radio")[0].matches(":disabled")).toBe(true);
  });

  it("is accessible", async () => {
    const { container } = render(<Appearance prefs={parsePrefs(null, false)} onChange={() => {}} />);
    const v = (await axe.run(container, { rules: { "color-contrast": { enabled: false } } })).violations;
    expect(v).toEqual([]);
  });
});
