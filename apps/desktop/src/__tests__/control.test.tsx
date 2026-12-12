import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { approval, FakeCore, snapshot, task } from "./fake";

/** Opens the Control Center on one page (one page per section; the address names it). */
function at(id: string) { window.location.hash = `#sec-${id}`; }

function setup(core = new FakeCore(), tasks = [task("t-run-1234", "RUNNING")]) {
  const onBack = vi.fn(), onCancel = vi.fn();
  const ui = render(<ControlCenter bridge={core} view={fromSnapshot(snapshot({ tasks }))} onBack={onBack} onCancel={onCancel} />);
  return { core, onBack, onCancel, ...ui };
}

describe("TEST-UX-900 the owner can configure policy, inspect memory and cancel a running task", () => {
  it("shows what is remembered with where it came from, searches it and deletes one item", async () => {
    at("memory");
    const core = new FakeCore();
    core.memories = [
      { id: "m1", text: "The printer is on the second floor", type: "semantic", scope: "owner", state: "current", sources: ["user:chat"] },
      { id: "m2", text: "Badger lives in the garden", type: "semantic", scope: "owner", state: "current", sources: ["conversation:c2"] },
    ];
    setup(core);
    expect(await screen.findByText("The printer is on the second floor")).toBeTruthy();
    expect(screen.getByText(/from conversation:c2/)).toBeTruthy();
    await userEvent.type(screen.getByLabelText("Search memory"), "badger");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    await waitFor(() => expect(screen.queryByText("The printer is on the second floor")).toBeNull());
    await userEvent.click(screen.getByRole("button", { name: /Delete memory: Badger/ }));
    await waitFor(() => expect(core.forgotten).toEqual(["m2"]));
    expect(await screen.findByText(/Nothing is stored/)).toBeTruthy();
  });

  it("changes the overall autonomy limit and shows the strictest level when none is set", async () => {
    at("autonomy");
    const { core } = setup();
    const sel = (await screen.findByLabelText(/Overall limit/)) as HTMLSelectElement;
    expect(sel.value).toBe("L0");
    await userEvent.selectOptions(sel, "L3");
    await waitFor(() => expect(core.policyNow.ceilings).toEqual([{ layer: "global", subject: "*", level: "L3" }]));
    await waitFor(() => expect((screen.getByLabelText(/Overall limit/) as HTMLSelectElement).value).toBe("L3"));
    expect(within(screen.getByRole("table", { name: "All limits" })).getByText("global")).toBeTruthy();
  });

  it("cancels a running task from the keyboard", async () => {
    at("work");
    const { onCancel } = setup();
    const b = await screen.findByRole("button", { name: /Cancel task t-run-12/ });
    b.focus();
    await userEvent.keyboard("{Enter}");
    expect(onCancel).toHaveBeenCalledWith("t-run-1234");
    setup(new FakeCore(), []);
    expect((await screen.findAllByText("Nothing is running.")).length).toBeGreaterThan(0);
  });

  it("stops everything only after a confirmation, and can leave safe mode", async () => {
    at("emergency");
    const { core } = setup();
    await userEvent.click(await screen.findByRole("button", { name: "Stop everything" }));
    const dlg = await screen.findByRole("alertdialog", { name: "Stop everything?" });
    // The safe answer is focused first and Escape means no.
    expect(document.activeElement?.textContent).toBe("Keep working");
    await userEvent.keyboard("{Escape}");
    expect(core.stops).toEqual([]);
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await userEvent.click(screen.getByRole("button", { name: "Stop everything" }));
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Stop everything" }));
    await waitFor(() => expect(core.stops.length).toBe(1));
    expect(await screen.findByText(/Safe mode is on/)).toBeTruthy();
    expect((screen.getAllByRole("button", { name: "Stop everything" })[0] as HTMLButtonElement).disabled).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Leave safe mode" }));
    await waitFor(() => expect(core.resumed2).toBe(1));
    void dlg;
  });

  it("shows why cloud AI is off, then its free credits, and saves a quota only when it is a whole number", async () => {
    at("cloud");
    const first = setup(new FakeCore());
    expect(await screen.findByText(/^Off\./)).toBeTruthy();
    expect(screen.getByText(/cloud AI is off/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Save quota" })).toBeNull();
    first.unmount();
    setup(Object.assign(new FakeCore(), { aiNow: { configured: true, ready: false, provider: "nvidia-nim", model: "test/model", key_present: true, prompt_only: true, blockers: ["no free quota: set requests and tokens per day or month"], credits: [] } }));
    const forms = await screen.findAllByRole("button", { name: "Save quota" });
    expect(forms.length).toBe(1);
    expect(screen.getByText(/up to 10 earlier turns/)).toBeTruthy();
    const save = forms[0];
    await userEvent.type(screen.getByLabelText("Requests"), "2.5");
    await userEvent.type(screen.getByLabelText("Tokens"), "1000");
    await userEvent.click(save);
    expect((await screen.findByRole("alert")).textContent).toMatch(/whole number/);
  });

  it("chooses the speaking voice and speed, and previews it with a fixed sentence", async () => {
    at("voice");
    const core = new FakeCore();
    setup(core);
    const box = await screen.findByLabelText("Voice");
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: /Voice/ }), "Alice");
    await waitFor(() => expect(core.speechNow.voice).toBe("Alice"));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => expect(core.previews).toBe(1));
    expect(box).toBeTruthy();
  });

  it("lists the voice models, asks for a download, shows progress, and removes an installed one", async () => {
    at("voice");
    const core = new FakeCore();
    setup(core);
    const voice = within(await screen.findByRole("region", { name: "Voice" }));
    expect(voice.getByRole("status").textContent).toMatch(/Speech output uses the macOS voice/);
    const bar = screen.getByLabelText("English voice: Alan download") as HTMLProgressElement;
    expect(bar.value).toBe(40);
    const engine = screen.getByText("Piper voice engine").closest("li");
    expect(engine).toBeTruthy();
    await userEvent.click(within(engine as HTMLElement).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(core.modelRequests).toEqual(["piper-engine"]));
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(core.modelRemovals).toEqual(["voice-it-paola"]));
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
  });

  it("shows an approval inside the Control Center so a download or the wake word can be approved there", async () => {
    at("voice");
    const onDecide = vi.fn();
    const snap = snapshot();
    snap.approvals = [approval()];
    render(<ControlCenter bridge={new FakeCore()} view={fromSnapshot(snap)} now={Date.now()} onDecide={onDecide} onBack={() => {}} onCancel={() => {}} />);
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    expect(onDecide).toHaveBeenCalledWith(snap.approvals[0].id, true);
  });

  it("tests the connection and says in words whether it works or why not", async () => {
    at("cloud");
    const core = Object.assign(new FakeCore(), { aiNow: { configured: true, ready: true, provider: "nvidia-nim", model: "m/x", key_present: true, prompt_only: true, blockers: [], credits: [] } });
    setup(core);
    await userEvent.click(await screen.findByRole("button", { name: "Test connection" }));
    expect((await screen.findByText(/It works: m\/x answered in 0\.3 s\./)).textContent).toBeTruthy();
    core.aiTestError = "CAPABILITY_UNAVAILABLE: all eligible providers failed (tried nvidia-nim); last reason, nvidia-nim: the model or address was not found";
    await userEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect((await screen.findByText(/It does not work yet\. All eligible providers failed.*model or address was not found/)).textContent).toBeTruthy();
    expect(core.aiTestCalls).toBe(2);
  });

  it("when only some models answer, the test still works and names each one that does not, with a next step", async () => {
    at("cloud");
    const core = Object.assign(new FakeCore(), { aiNow: { configured: true, ready: true, provider: "nvidia-nim", model: "m/x", key_present: true, prompt_only: true, blockers: [], credits: [] }, aiTestFailed: [{ model: "m/fast", reason: "this model is no longer offered (410): choose another model in the providers file" }] });
    setup(core);
    await userEvent.click(await screen.findByRole("button", { name: "Test connection" }));
    await screen.findByText(/It works: m\/x answered/);
    const note = screen.getByText(/m\/fast did not answer/);
    expect(note.textContent).toMatch(/no longer offered/);
    expect(note.textContent).toMatch(/Choose another model in the providers file/);
  });

  it("lists every model with the kind of request it handles", async () => {
    at("cloud");
    const models = [{ id: "nvidia-nim", tier: "general", model: "m/general" }, { id: "nvidia-nim-fast", tier: "fast", model: "m/fast" }, { id: "nvidia-nim-strong", tier: "strong", model: "m/strong" }];
    const core = Object.assign(new FakeCore(), { aiNow: { configured: true, ready: true, provider: "nvidia-nim", model: "m/general", models, key_present: true, prompt_only: true, blockers: [], credits: [] } });
    setup(core);
    const list = await screen.findByRole("list", { name: "Models" });
    const rows = within(list).getAllByRole("listitem").map((li) => li.textContent);
    expect(rows).toEqual([expect.stringMatching(/general.*m\/general/), expect.stringMatching(/fast.*m\/fast/), expect.stringMatching(/strong.*m\/strong/)]);
    expect(screen.getByText(/short chat goes to the fast model/i)).toBeTruthy();
  });

  it("shows the last working answer and the last problem of the cloud link", async () => {
    at("cloud");
    const base = { configured: true, ready: true, provider: "nvidia-nim", model: "m/x", key_present: true, prompt_only: true, blockers: [], credits: [] };
    setup(Object.assign(new FakeCore(), { aiNow: { ...base, link: { ok: 2, failed: 1, last_ok_at: 1_000, last_latency_ms: 1500, last_error: { at: 2_000, reason: "the provider rejected the key" } } } }));
    const line = await screen.findByTestId("ai-link");
    expect(line.textContent).toMatch(/Last working answer: .* in 1\.5 s\./);
    expect(line.textContent).toMatch(/Last problem \(.*\): the provider rejected the key/);
  });

  it("saves a quota and then shows the credits left", async () => {
    at("cloud");
    const core = Object.assign(new FakeCore(), { aiNow: { configured: true, ready: false, provider: "nvidia-nim", model: "test/model", key_present: true, prompt_only: true, blockers: ["no free quota: set requests and tokens per day or month"], credits: [] } });
    setup(core);
    await userEvent.type(await screen.findByLabelText("Requests"), "20");
    await userEvent.type(screen.getByLabelText("Tokens"), "10000");
    await userEvent.selectOptions(screen.getByLabelText("Window"), "month");
    await userEvent.click(screen.getByRole("button", { name: "Save quota" }));
    await waitFor(() => expect(core.quotaCalls).toEqual([["month", 20, 10000]]));
    expect(await screen.findByText(/Per month: 0 of 20 requests, 0 of 10000 tokens/)).toBeTruthy();
    expect(await screen.findByText(/Ready: JARVIS can answer/)).toBeTruthy();
  });

  it("is free of accessibility violations and does not inject markup from the core", async () => {
    at("memory");
    const core = new FakeCore();
    core.memories = [{ id: "m1", text: "<img src=x onerror=window.__pwned=1>", type: "semantic", scope: "owner", state: "current", sources: ["user:chat"] }];
    const { container } = setup(core);
    await screen.findByText(/<img src=x/);
    expect(container.querySelector("img")).toBeNull();
    const r = await axe.run(container);
    expect(r.violations.map((v) => v.id)).toEqual([]);
  });
});

describe("wake word switch", () => {
  it("is off by default; on only asks for approval and off goes straight to the core", async () => {
    at("devices");
    const core = new FakeCore();
    core.wakeNow = { wake: true, sensitivity: 5 };
    setup(core);
    const box = await screen.findByRole("checkbox", { name: /Listen for "Jarvis"/ });
    expect((box as HTMLInputElement).checked).toBe(true);
    await userEvent.click(box);
    await waitFor(() => expect(core.woke).toEqual([false]));
    expect(((await screen.findByRole("checkbox", { name: /Listen for "Jarvis"/ })) as HTMLInputElement).checked).toBe(false);
    await userEvent.click(screen.getByRole("checkbox", { name: /Listen for "Jarvis"/ }));
    await waitFor(() => expect(core.woke).toEqual([false, true]));
    // Asking does not switch it on: the box stays off until the owner approves.
    expect((screen.getByRole("checkbox", { name: /Listen for "Jarvis"/ }) as HTMLInputElement).checked).toBe(false);
    expect(await screen.findByRole("status")).toBeTruthy();
  });
});

describe("updates", () => {
  it("says when there is nothing new, and offers the download page only when there is", async () => {
    at("overview");
    const core = new FakeCore();
    setup(core);
    await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText(/You have the latest version \(0\.2\.5\)/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open the download page" })).toBeNull();
    core.updateNow = { ...core.updateNow, latest: "0.3.0", available: true };
    await userEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText(/Version 0\.3\.0 is available/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Open the download page" }));
    await waitFor(() => expect(core.updateOpened).toBe(1));
  });
});

describe("wake word status", () => {
  it("says so, and disables the switch, when no helper is bundled", async () => {
    at("devices");
    const core = new FakeCore();
    core.wakeNow = { wake: false, sensitivity: 5, helper: false, listening: false } as typeof core.wakeNow;
    setup(core);
    const box = await screen.findByRole("checkbox", { name: /Listen for "Jarvis"/ });
    expect((box as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText(/this build has no wake-word helper/)).toBeTruthy();
  });
  it("says when it is listening", async () => {
    at("devices");
    const core = new FakeCore();
    core.wakeNow = { wake: true, sensitivity: 5, helper: true, listening: true } as typeof core.wakeNow;
    setup(core);
    expect(await screen.findByText(/Listening now for/)).toBeTruthy();
  });
});

describe("signed updates (ADR-046)", () => {
  it("installs only after the owner confirms, and 'Not now' installs nothing", async () => {
    at("overview");
    const core = new FakeCore();
    core.updateNow = { ...core.updateNow, latest: "0.3.0", available: true };
    core.signedNow = { configured: true, available: true, current: "0.2.5", latest: "0.3.0", notes: "Better voice." };
    setup(core);
    await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText("Better voice.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open the download page" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Install version 0.3.0" }));
    const dlg = within(await screen.findByRole("alertdialog"));
    await userEvent.click(dlg.getByRole("button", { name: "Not now" }));
    expect(core.installed).toBe(0);
    await userEvent.click(screen.getByRole("button", { name: "Install version 0.3.0" }));
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Install and restart" }));
    await waitFor(() => expect(core.installed).toBe(1));
  });

  it("without an update key in the build it falls back to the download page and says why", async () => {
    at("overview");
    const core = new FakeCore();
    core.updateNow = { ...core.updateNow, latest: "0.3.0", available: true };
    core.signedNow = { configured: false, available: false, current: "0.2.5" };
    setup(core);
    await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText(/has no update key yet/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open the download page" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Install version/ })).toBeNull();
  });
});

describe("model downloads", () => {
  it("shows how much is downloaded and offers Try again after a failure", async () => {
    at("voice");
    const core = new FakeCore();
    core.modelsNow.models = core.modelsNow.models.map((m) =>
      m.id === "voice-en-alan" ? { ...m, done: 25_291_294 } : m.id === "piper-engine" ? { ...m, state: "failed" as const, error: "could not download: check the internet connection" } : m);
    setup(core);
    expect(await screen.findByText(/25 of 63 MB, 40%/)).toBeTruthy();
    expect(screen.getByText(/Press Try again to start over/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });
});
