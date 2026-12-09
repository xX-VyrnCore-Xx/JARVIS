import { describe, expect, it, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { App } from "../App";
import { filterCommands, Palette, type Command } from "../ui/Palette";
import { FakeCore } from "./fake";

beforeEach(() => { localStorage.clear(); window.location.hash = ""; document.documentElement.removeAttribute("data-theme"); });

const cmds = (log: string[]): Command[] => [
  { id: "a", group: "Go to", label: "Workspace", run: () => log.push("a") },
  { id: "b", group: "Theme", label: "Light", run: () => log.push("b") },
  { id: "c", group: "Theme", label: "Dark", run: () => log.push("c") },
];

describe("the command palette", () => {
  it("matches every typed word in any order, ignoring case", () => {
    const l = cmds([]);
    expect(filterCommands(l, "").length).toBe(3);
    expect(filterCommands(l, "theme LIGHT").map((c) => c.id)).toEqual(["b"]);
    expect(filterCommands(l, "light theme").map((c) => c.id)).toEqual(["b"]);
    expect(filterCommands(l, "zzz")).toEqual([]);
  });

  it("runs nothing until Enter or a click, moves with the arrows and closes with Escape", async () => {
    const log: string[] = []; let closed = 0;
    const user = userEvent.setup();
    render(<Palette commands={cmds(log)} onClose={() => closed++} />);
    expect(document.activeElement).toBe(screen.getByRole("combobox", { name: "Type a command" }));
    await user.keyboard("theme");
    expect(log).toEqual([]);
    await user.keyboard("{ArrowDown}{Enter}");
    expect(log).toEqual(["c"]);
    expect(closed).toBe(1);
    await user.click(screen.getByRole("option", { name: /Light/ }) as HTMLElement);
    expect(log).toEqual(["c", "b"]);
  });

  it("says when nothing matches and closes on Escape", async () => {
    let closed = 0;
    const user = userEvent.setup();
    render(<Palette commands={cmds([])} onClose={() => closed++} />);
    await user.keyboard("qqq");
    expect(screen.getByRole("status").textContent).toBe("Nothing matches.");
    await user.keyboard("{Escape}");
    expect(closed).toBe(1);
  });

  it("opens with Ctrl+K from anywhere, takes you to a screen and changes the theme", async () => {
    const user = userEvent.setup();
    render(<App bridge={new FakeCore()} />);
    await user.keyboard("{Control>}k{/Control}");
    await user.keyboard("work");
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("main", { name: "Workspace" })).toBeTruthy();
    await user.keyboard("{Control>}k{/Control}");
    await user.keyboard("theme light{Enter}");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(screen.queryByRole("dialog", { name: "Command palette" })).toBeNull();
  });

  it("opens a Control Center page directly and is accessible", async () => {
    const user = userEvent.setup();
    const { container } = render(<App bridge={new FakeCore()} />);
    await user.keyboard("{Control>}k{/Control}");
    expect((await axe.run(container, { rules: { "color-contrast": { enabled: false } } })).violations).toEqual([]);
    await user.keyboard("appearance{Enter}");
    expect(await screen.findByRole("heading", { name: "Theme" })).toBeTruthy();
  });
});
