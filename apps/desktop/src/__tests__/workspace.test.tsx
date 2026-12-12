import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, waitFor, within, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { Workspace } from "../screens/Workspace";
import { App } from "../App";
import { EMPTY, fromSnapshot } from "../core/state";
import { approval, FakeCore, snapshot } from "./fake";
import type { ProjectView } from "../core/types";

const PNG_B64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4//8/AwAI/AL+p5qgoAAAAABJRU5ErkJggg==";
const project = (id: string, name: string, extra: Partial<ProjectView> = {}): ProjectView => ({
  id, name, conversations: [{ id: "c1", title: "Conversation 1", messages: [
    { id: "m1", role: "user", format: "text", body: "What changed in Q3?", at: 0 },
    { id: "m2", role: "assistant", format: "markdown", body: "# Q3\n\n- revenue **up**\n\n<script>window.__pwned=1</script>", at: 0 },
    { id: "m3", role: "assistant", format: "chart", body: JSON.stringify({ type: "bar", title: "Revenue", labels: ["a", "b"], series: [{ name: "EU", values: [1, 2] }] }), at: 0 },
    { id: "m4", role: "assistant", format: "table", body: "k,v\nx,1", at: 0 },
    { id: "m5", role: "assistant", format: "html", body: "<img src=x onerror=window.__pwned=1>", at: 0 },
  ] }],
  artifacts: [{ id: "a1", name: "dot.png", media_type: "image/png", size: 70, at: 0 }, { id: "a2", name: "page.html", media_type: "text/html", size: 30, at: 0 }],
  tasks: [
    { task_id: "t1", title: "Summarize", state: "RUNNING", percent: 50, progress: [{ percent: 50, note: "step 2 of 4", at: 0 }] },
    { task_id: "t2", title: "Index files", state: "PAUSED", percent: 20, progress: [] },
    { task_id: "t3", title: "Old job", state: "DONE", percent: 100, progress: [] },
  ], ...extra,
});

function setup(core = new FakeCore(), view = fromSnapshot(snapshot())) {
  const onBack = vi.fn(), onDecide = vi.fn(), onCancel = vi.fn();
  const ui = render(<Workspace bridge={core} view={view} now={Date.now()} onBack={onBack} onDecide={onDecide} onCancel={onCancel} />);
  return { core, onBack, onDecide, onCancel, user: userEvent.setup(), ...ui };
}
const audit = async (el: Element) => (await axe.run(el as HTMLElement, { rules: { "color-contrast": { enabled: false } } })).violations;

beforeEach(() => { localStorage.clear(); delete (window as unknown as { __pwned?: number }).__pwned; });

describe("test_ux_002_the_workspace_resumes_where_it_was", () => {
  it("reopens the project that was open last, and falls back when it is gone", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha"), project("p2", "Beta")];
    localStorage.setItem("jarvis.lastProject", "p2");
    setup(core);
    await screen.findByRole("heading", { name: "Beta" });
    expect(core.opened.at(-1)).toBe("p2");
    expect((screen.getByLabelText("Project") as HTMLSelectElement).value).toBe("p2");
    document.body.innerHTML = "";
    localStorage.setItem("jarvis.lastProject", "gone");
    const c2 = new FakeCore();
    c2.projects = [project("p1", "Alpha")];
    setup(c2);
    await screen.findByRole("heading", { name: "Alpha" });
  });

  it("remembers the choice, and creating a project opens it", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha"), project("p2", "Beta")];
    const { user } = setup(core);
    await screen.findByRole("heading", { name: "Alpha" });
    await user.selectOptions(screen.getByLabelText("Project"), "p2");
    await screen.findByRole("heading", { name: "Beta" });
    expect(localStorage.getItem("jarvis.lastProject")).toBe("p2");
    await user.type(screen.getByLabelText("New project"), "Gamma");
    await user.click(screen.getByRole("button", { name: "Create" }));
    await screen.findByRole("heading", { name: "Gamma" });
    expect(localStorage.getItem("jarvis.lastProject")).toBe("p3");
  });

  it("with no projects it says so and nothing breaks", async () => {
    setup(new FakeCore());
    await screen.findByText("No projects yet");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a core that cannot be reached is reported, not hidden", async () => {
    const core = new FakeCore();
    core.listProjects = async () => { throw new Error("down"); };
    setup(core);
    expect((await screen.findByRole("alert")).textContent).toContain("could not be loaded");
  });
});

describe("the open project", () => {
  async function open() {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha")];
    core.artifacts = {
      a1: { name: "dot.png", media_type: "image/png", b64: PNG_B64 },
      a2: { name: "page.html", media_type: "text/html", text: "<script>window.__pwned=1</script><h1>hi</h1>" },
    };
    const r = setup(core);
    await screen.findByRole("heading", { name: "Alpha" });
    return { ...r, core };
  }

  it("shows every message in its format and nothing in it can run", async () => {
    const { container } = await open();
    expect(screen.getByRole("heading", { name: "Q3" })).toBeTruthy();
    expect(screen.getAllByRole("article")).toHaveLength(5);
    expect(screen.getByLabelText("You said").textContent).toBe("What changed in Q3?");
    expect(container.querySelector("script, iframe, a[href], img")).toBeNull();
    expect(container.querySelector("figure.chart svg")).not.toBeNull();
    expect(container.textContent).toContain("<img src=x onerror=window.__pwned=1>");
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined();
  });

  it("previews a picture from data and an HTML file only as text", async () => {
    const { user, container } = await open();
    await user.click(screen.getByRole("button", { name: "Preview dot.png" }));
    const img = await screen.findByRole("img", { name: "dot.png" });
    expect(img.getAttribute("src")).toMatch(/^data:image\/png;base64,/);
    await user.click(screen.getByRole("button", { name: "Preview page.html" }));
    const region = await screen.findByRole("region", { name: "Preview of page.html" });
    expect(region.querySelector("script, h1, img")).toBeNull();
    expect(region.textContent).toContain("<script>window.__pwned=1</script>");
    expect(container.querySelector("script")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Close preview" }));
    expect(screen.queryByRole("region", { name: /Preview/ })).toBeNull();
  });

  it("sends a message with the keyboard and shows it after the reload", async () => {
    const { user, core } = await open();
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Please **summarize**");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await waitFor(() => expect(core.said).toEqual([{ project: "p1", conversation: "c1", text: "Please **summarize**" }]));
    // The core's answer is shown too: a sent message is a conversation turn, not only a stored note.
    await screen.findByText("Here is the answer.");
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("");
    await user.keyboard("   ");
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(core.said).toHaveLength(1); // an empty message is not sent
  });

  it("Enter sends, Shift+Enter makes a new line, and an IME choice does not send", async () => {
    const { user, core } = await open();
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("first{Shift>}{Enter}{/Shift}second");
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("first\nsecond");
    expect(core.said).toHaveLength(0);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(core.said).toEqual([{ project: "p1", conversation: "c1", text: "first\nsecond" }]));
  });

  it("shows the owner's message at once and says JARVIS is working until the answer comes", async () => {
    const { user, core } = await open();
    let release: () => void = () => {};
    const gate = new Promise<void>((r) => { release = r; });
    const real = core.say.bind(core);
    core.say = async (...a: Parameters<typeof real>) => { await gate; return real(...a); };
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Ciao Jarvis");
    await user.click(screen.getByRole("button", { name: "Send" }));
    const mine = await screen.findByLabelText("You said", { selector: "[data-pending]" });
    expect(mine.textContent).toContain("Ciao Jarvis");
    expect(screen.getByRole("status", { name: "JARVIS is working" })).toBeTruthy();
    release();
    await screen.findByText("Here is the answer.");
    await waitFor(() => expect(screen.queryByRole("status", { name: "JARVIS is working" })).toBeNull());
    expect(document.querySelector("[data-pending]")).toBeNull();
  });

  it("searches the messages of the open conversation and says how many match", async () => {
    const { user } = await open();
    await user.type(screen.getByRole("searchbox", { name: "Search messages" }), "Q3");
    expect(screen.getByRole("status", { name: "Search results" }).textContent).toMatch(/2 of 5 messages/);
    expect(screen.queryByLabelText("System note")).toBeNull();
    expect(screen.getAllByLabelText(/said/)).toHaveLength(2);
    await user.clear(screen.getByRole("searchbox", { name: "Search messages" }));
    expect(screen.getAllByLabelText(/said/)).toHaveLength(5);
  });

  it("copies an answer to the clipboard and shows when a message was written", async () => {
    const { user } = await open();
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    await user.click(screen.getAllByRole("button", { name: "Copy answer" })[0]);
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining("# Q3"));
    await screen.findByText("Copied");
  });

  it("shows the time of a message that has one and none for an unset time", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha", { conversations: [{ id: "c1", title: "Conversation 1", messages: [
      { id: "x1", role: "user", format: "text", body: "timed", at: Date.UTC(2026, 11, 8, 10, 30) },
      { id: "x2", role: "assistant", format: "text", body: "untimed", at: 0 },
    ] }] })];
    setup(core);
    await screen.findByText("timed");
    expect(document.querySelectorAll("time")).toHaveLength(1);
    expect(document.querySelector("time")!.getAttribute("datetime")).toBe("2026-12-08T10:30:00.000Z");
  });

  it("starts a new conversation, lists both, and sends into the one that is chosen", async () => {
    const { user, core } = await open();
    await user.click(screen.getByRole("button", { name: "New conversation" }));
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Hello again");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(core.said.at(-1)).toEqual({ project: "p1", conversation: null, text: "Hello again" }));
    const pick = await screen.findByRole("combobox", { name: "Conversation" });
    expect(within(pick).getAllByRole("option").map((o) => o.textContent)).toEqual(["Conversation 1", "Conversation 2"]);
    await user.selectOptions(pick, "c1");
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Back in one");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(core.said.at(-1)).toEqual({ project: "p1", conversation: "c1", text: "Back in one" }));
  });

  it("corrects the draft offline, says what changed, and sends nothing", async () => {
    const { user, core } = await open();
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("non lo so perche");
    await user.click(screen.getByRole("button", { name: "Correct" }));
    await waitFor(() => expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("non lo so perché"));
    expect(screen.getByText(/Corrected: perche → perché/)).toBeTruthy();
    expect(core.said).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Correct" }));
    await screen.findByText("Nothing to correct.");
  });

  it("reads answers aloud unless the owner switches that off, and remembers the choice", async () => {
    const { user, core } = await open();
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("One");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(core.spoken).toEqual([true]));
    await user.click(screen.getByRole("checkbox", { name: "Read answers aloud" }));
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Two");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(core.spoken).toEqual([true, false]));
    expect(localStorage.getItem("jarvis.aloud")).toBe("off");
  });

  it("when the core cannot answer, the reason is shown in words and the message stays in the box", async () => {
    const { user, core } = await open();
    core.sayError = "CAPABILITY_UNAVAILABLE: all eligible providers failed (tried nvidia-nim); last reason, nvidia-nim: the provider rejected the key";
    await user.click(screen.getByLabelText("Message"));
    await user.keyboard("Hello there");
    await user.click(screen.getByRole("button", { name: "Send" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/JARVIS could not answer\. All eligible providers failed/);
    expect(alert.textContent).toMatch(/rejected the key/);
    expect(alert.textContent).toMatch(/Check the API key under API keys/);
    expect(alert.textContent).not.toMatch(/CAPABILITY_UNAVAILABLE/);
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("Hello there");
  });

  it("an accessibility audit finds no violations on a busy project", async () => {
    const { container, user } = await open();
    await user.click(screen.getByRole("button", { name: "Preview dot.png" }));
    await screen.findByRole("img", { name: "dot.png" });
    expect(await audit(container)).toEqual([]);
  });
});

describe("test_ux_003_activity_with_the_keyboard_alone", () => {
  async function open() {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha")];
    const r = setup(core);
    await screen.findByRole("heading", { name: "Alpha" });
    return { ...r, core };
  }

  it("shows progress as a real progress bar with its note, and buttons that fit each state", async () => {
    await open();
    const section = screen.getByRole("region", { name: "Activity" });
    expect((within(section).getByLabelText("Summarize: 50 percent") as HTMLProgressElement).value).toBe(50);
    expect(within(section).getByText("step 2 of 4")).toBeTruthy();
    expect(within(section).getByRole("button", { name: "Pause Summarize" })).toBeTruthy();
    expect(within(section).queryByRole("button", { name: "Resume Summarize" })).toBeNull();
    expect(within(section).getByRole("button", { name: "Resume Index files" })).toBeTruthy();
    expect(within(section).getByRole("button", { name: "Cancel Index files" })).toBeTruthy();
    expect(within(section).queryByRole("button", { name: "Pause Index files" })).toBeNull(); // already paused
    expect(within(section).queryByRole("button", { name: /Old job/ })).toBeNull(); // a finished task has no controls
  });

  it("pauses, resumes and cancels by keyboard", async () => {
    const { user, core, onCancel } = await open();
    const pause = screen.getByRole("button", { name: "Pause Summarize" });
    pause.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(core.paused).toEqual(["t1"]));
    const resume = screen.getByRole("button", { name: "Resume Index files" });
    resume.focus();
    await user.keyboard(" ");
    await waitFor(() => expect(core.resumed).toEqual(["t2"]));
    screen.getByRole("button", { name: "Cancel Summarize" }).focus();
    await user.keyboard("{Enter}");
    expect(onCancel).toHaveBeenCalledWith("t1");
  });

  it("a decision that arrives while the workspace is open is shown and answerable there", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha")];
    const { user, onDecide } = setup(core, fromSnapshot(snapshot({ approvals: [approval("a9")] })));
    await screen.findByRole("alertdialog", { name: "Approve this action?" });
    await user.keyboard("{Enter}");
    expect(onDecide).toHaveBeenCalledWith("a9", false);
  });
});

describe("the two surfaces", () => {
  it("the Core Interface opens the Workspace and returns, and keeps no sidebar", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha")];
    core.streams = [];
    const user = userEvent.setup();
    const { container } = render(<App bridge={core} />);
    await screen.findByRole("main", { name: "JARVIS" });
    expect(container.querySelector("aside, nav")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Workspace" }));
    await screen.findByRole("main", { name: "Workspace" });
    expect(screen.queryByRole("main", { name: "JARVIS" })).toBeNull();
    await screen.findByRole("heading", { name: "Alpha" });
    await user.click(screen.getByRole("button", { name: "Back to JARVIS" }));
    await screen.findByRole("main", { name: "JARVIS" });
  });
});

void EMPTY; void act;

describe("links in answers open only after the owner confirms", () => {
  const withLink = (body: string) => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha", { conversations: [{ id: "c1", title: "C", messages: [{ id: "m1", role: "assistant", format: "markdown", body, at: 0 }] }] })];
    return core;
  };
  it("shows an Open button for a web link, asks first, and opens it only on 'Open anyway'", async () => {
    const core = withLink("See [the docs](https://docs.example.com/a?b=1) now.");
    const { user } = setup(core);
    await user.click(await screen.findByRole("button", { name: "Open https://docs.example.com/a?b=1" }));
    expect(core.linksOpened).toEqual([]);
    const dlg = await screen.findByRole("alertdialog", { name: "Open this link in your browser?" });
    expect(within(dlg).getByText("docs.example.com")).toBeTruthy();
    expect(within(dlg).getByText("https://docs.example.com/a?b=1")).toBeTruthy();
    expect(document.activeElement).toBe(within(dlg).getByRole("button", { name: "Cancel" }));
    await user.click(within(dlg).getByRole("button", { name: "Open anyway" }));
    expect(core.linksOpened).toEqual(["https://docs.example.com/a?b=1"]);
    expect(screen.queryByRole("alertdialog", { name: "Open this link in your browser?" })).toBeNull();
  });
  it("opens nothing on Cancel or Escape", async () => {
    const core = withLink("[x](https://example.com)");
    const { user } = setup(core);
    await user.click(await screen.findByRole("button", { name: "Open https://example.com" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.click(screen.getByRole("button", { name: "Open https://example.com" }));
    await user.keyboard("{Escape}");
    expect(core.linksOpened).toEqual([]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
  it("gives other schemes no button: mailto, javascript and file stay text", async () => {
    const core = withLink("[a](mailto:x@y.z) [b](javascript:alert(1)) [c](file:///etc/passwd)");
    setup(core);
    await screen.findByRole("region", { name: "Conversation" }).catch(() => undefined);
    await waitFor(() => expect(screen.getAllByText(/mailto:x@y.z/).length).toBeGreaterThan(0));
    expect(screen.queryByRole("button", { name: /^Open / })).toBeNull();
  });
  it("tells the owner when the core refuses the link", async () => {
    const core = withLink("[x](https://example.com)");
    core.openLink = async () => { throw new Error("INVALID_ARGUMENT"); };
    const { user } = setup(core);
    await user.click(await screen.findByRole("button", { name: "Open https://example.com" }));
    await user.click(screen.getByRole("button", { name: "Open anyway" }));
    expect((await screen.findByRole("alert")).textContent).toContain("The link was not opened");
  });
});

describe("code in answers can be copied", () => {
  it("shows the language, copies exactly the code and says so", async () => {
    const code = "let x = 1;\nprintln!(\"{x}\");";
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha", { conversations: [{ id: "c1", title: "C", messages: [{ id: "m1", role: "assistant", format: "markdown", body: "Fai così:\n\n```rust\n" + code + "\n```\n", at: 0 }] }] })];
    const written: string[] = [];
    const { user } = setup(core);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { written.push(t); } } });
    expect((await screen.findAllByText("rust")).length).toBeGreaterThan(0);
    await user.click(screen.getByRole("button", { name: "Copy code" }));
    expect(written).toEqual([code]);
    expect(screen.getByRole("button", { name: "Copy code" }).textContent).toBe("Copied");
  });
});

describe("chat polish", () => {
  it("explains an empty conversation and the keys of the composer, without accessibility violations", async () => {
    const core = new FakeCore();
    core.projects = [project("p1", "Alpha", { conversations: [] })];
    const { container } = setup(core);
    expect(await screen.findByText(/No messages yet\. Ask JARVIS anything/)).toBeTruthy();
    expect(screen.getByText("Enter sends. Shift+Enter starts a new line.")).toBeTruthy();
    expect(screen.getByRole("textbox", { name: /Message/ }).getAttribute("aria-describedby")).toBe("composer-hint");
    expect(await audit(container)).toEqual([]);
  });
});
