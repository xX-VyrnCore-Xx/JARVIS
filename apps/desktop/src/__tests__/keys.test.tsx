import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

/** Opens the Control Center on one page (one page per section; the address names it). */
function at(id: string) { window.location.hash = `#sec-${id}`; }

function setup(core: FakeCore) {
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

describe("TEST-UX-904 the owner enters API keys and app connections in the Control Center", () => {
  it("saves a key through a password field, empties the field at once and never shows the key again", async () => {
    at("keys");
    const core = new FakeCore();
    const { container } = setup(core);
    const k = within(await screen.findByRole("region", { name: "API keys" }));
    const field = (await k.findByLabelText("Enter key for NVIDIA NIM")) as HTMLInputElement;
    expect(field.type).toBe("password");
    expect(field.autocomplete).toBe("off");
    expect((k.getByRole("button", { name: "Save key" }) as HTMLButtonElement).disabled).toBe(true);
    await userEvent.type(field, "synthetic-key-123456");
    await userEvent.click(k.getByRole("button", { name: "Save key" }));
    expect(core.keyCalls).toEqual([["provider:nvidia-nim", "synthetic-key-123456"]]);
    expect(await k.findByText("Key saved")).toBeTruthy();
    expect((await k.findByLabelText("Replace key for NVIDIA NIM") as HTMLInputElement).value).toBe("");
    expect(container.textContent).not.toContain("synthetic-key-123456");
    expect(container.innerHTML).not.toContain("synthetic-key-123456");
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("removes a saved key on request", async () => {
    at("keys");
    const core = new FakeCore();
    core.credentialsNow.slots[0].saved = true;
    setup(core);
    const k = within(await screen.findByRole("region", { name: "API keys" }));
    await userEvent.click(await k.findByRole("button", { name: "Remove the key for NVIDIA NIM" }));
    expect(core.keyCalls).toEqual([["provider:nvidia-nim", ""]]);
    expect(await k.findByText("No key")).toBeTruthy();
  });

  it("app connections say a saved key does not connect the app, and offer no key field without the Keychain", async () => {
    at("apps");
    const core = new FakeCore();
    setup(core);
    const a = within(await screen.findByRole("region", { name: "Connections" }));
    expect(await a.findByText(/does not connect the app/)).toBeTruthy();
    expect(a.getByText(/No connector uses this key yet/)).toBeTruthy(); // Slack: a key can be kept, nothing reads it
    const off = new FakeCore();
    off.credentialsNow = { keychain: false, reason: "the Keychain is not available, so no key can be stored", slots: off.credentialsNow.slots };
    at("keys");
    setup(off);
    const k = within(await screen.findByRole("region", { name: "API keys" }));
    expect(await k.findByText(/Keychain is not available/)).toBeTruthy();
    expect((k.getByLabelText("Enter key for NVIDIA NIM") as HTMLInputElement).disabled).toBe(true);
  });

  it("shows workflows, agents and learning, and creating an agent only sends a request", async () => {
    at("workflows");
    const core = new FakeCore();
    core.workflowsNow = { enabled: true, runs: [{ id: "abcdef12-0", state: "SUCCEEDED", revision: 1, created_at: 0, steps: [{ name: "list", tool: "fs.list", state: "DONE", attempts: 1, result: "x" }] }] };
    core.agentsNow.profiles = [{ name: "generalist", tools: [{ id: "fs.list", status: "implemented" }, { id: "web.research", status: "planned" }], scopes: [] }];
    const { container } = setup(core);
    const w = within(await screen.findByRole("region", { name: "Workflows" }));
    expect(await w.findByText("abcdef12")).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Agents" }));
    const a = within(await screen.findByRole("region", { name: "Agents" }));
    expect(await a.findByText(/1 of 2 tools can run today/)).toBeTruthy();
    expect(a.getByText(/only after you approve it in Approvals/)).toBeTruthy();
    expect(a.getAllByRole("button").map((b) => b.textContent)).toEqual(["Create agent"]);
    await userEvent.click(a.getByRole("button", { name: "Create agent" }));
    expect(core.requests).toEqual(["agent:generalist:2"]);
    await userEvent.click(screen.getByRole("link", { name: "Learning" }));
    const l = within(await screen.findByRole("region", { name: "Learning" }));
    expect(await l.findByText(/Nothing is being collected/)).toBeTruthy();
    expect(l.getAllByRole("button").map((b) => [b.textContent, (b as HTMLButtonElement).disabled])).toEqual([["Delete what was collected", true]]);
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("GitHub is read only: it appears once a key is saved, runs only on a button and shows names as text", async () => {
    at("apps");
    const core = new FakeCore();
    core.githubReposNow = [{ name: "octo/<img src=x onerror=alert(1)>", private: true, updated_at: "2026-12-01T00:00:00Z", open_issues: 2 }];
    const { container } = setup(core);
    const a = within(await screen.findByRole("region", { name: "Connections" }));
    expect(a.queryByRole("region", { name: "GitHub connection" })).toBeNull();
    await userEvent.type(await a.findByLabelText("Enter key for GitHub"), "synthetic-gh-token-123");
    await userEvent.click(a.getAllByRole("button", { name: "Save key" })[0]);
    const g = within(await a.findByRole("region", { name: "GitHub connection" }));
    expect(core.githubCalls).toEqual([]); // nothing runs until the owner asks
    expect(g.getByText("Read only")).toBeTruthy();
    expect(g.getAllByRole("button").map((b) => b.textContent)).toEqual(["Check connection", "Show my repositories"]);
    expect(g.getByText("Not checked yet")).toBeTruthy();
    await userEvent.click(g.getByRole("button", { name: "Check connection" }));
    expect(await g.findByText("octo")).toBeTruthy();
    expect(g.getByText("Connected")).toBeTruthy();
    await userEvent.click(g.getByRole("button", { name: "Show my repositories" }));
    expect(await g.findByText(/<img src=x onerror=alert\(1\)>/)).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(g.getByText("private")).toBeTruthy();
    expect(g.getByText("2 open issues")).toBeTruthy();
    expect(core.githubCalls).toEqual(["check", "repos"]);
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("says so, without details, when GitHub refuses", async () => {
    at("apps");
    const core = new FakeCore();
    core.credentialsNow.slots[1].saved = true;
    core.githubFails = true;
    setup(core);
    const g = within(await screen.findByRole("region", { name: "GitHub connection" }));
    await userEvent.click(g.getByRole("button", { name: "Check connection" }));
    expect((await g.findByRole("alert")).textContent).toMatch(/could not be reached, or it did not accept the key/);
    expect(g.getByText("Could not connect")).toBeTruthy();
  });

  it("learning permissions start refused, change only on a click, and what was collected can be deleted", async () => {
    at("learning");
    const core = new FakeCore();
    const { container } = setup(core);
    const l = within(await screen.findByRole("region", { name: "Learning" }));
    const boxes = (await l.findAllByRole("checkbox")) as HTMLInputElement[];
    expect(boxes.map((b) => b.checked)).toEqual([false, false]);
    expect(core.consentCalls).toEqual([]);
    expect(l.getByText(/never sent anywhere and not used to train anything/)).toBeTruthy();
    await userEvent.click(l.getByRole("checkbox", { name: /Learn from the outcome of tasks/ }));
    expect(core.consentCalls).toEqual([["outcomes", true]]);
    expect(((await l.findByRole("checkbox", { name: /Learn from the outcome of tasks/ })) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(l.getByRole("checkbox", { name: /Learn from the outcome of tasks/ }));
    expect(core.consentCalls).toEqual([["outcomes", true], ["outcomes", false]]);
    core.learningNow.outcomes.count = 7;
    await userEvent.click(l.getByRole("checkbox", { name: /Learn from the outcome of tasks/ }));
    expect(await l.findByText(/7 outcomes kept/)).toBeTruthy();
    await userEvent.click(l.getByRole("button", { name: "Delete what was collected" }));
    expect(core.deleteCalls).toBe(1);
    expect(await l.findByText(/0 outcomes kept/)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("devices are a list in words; adding one only sends a request and revoking needs none", async () => {
    at("devices");
    const core = new FakeCore();
    core.devicesNow.devices = [
      { id: "dev-0123456789abcdef", name: "<b>Phone</b>", state: "pending", capabilities: ["notify"], expires_at: 0 },
      { id: "dev-fedcba9876543210", name: "Tablet", state: "expired", capabilities: [], expires_at: 1 },
    ];
    const { container } = setup(core);
    const d = within(await screen.findByRole("region", { name: "Devices" }));
    expect(await d.findByText(/2 devices are known/)).toBeTruthy();
    expect(d.getByText("<b>Phone</b>")).toBeTruthy();
    expect(container.querySelector("b")).toBeNull();
    expect(d.getByText("waiting for your approval")).toBeTruthy();
    expect(d.getByText("approval ended")).toBeTruthy();
    expect(d.getByText(/only after you approve it in Approvals/)).toBeTruthy();
    // The form cannot send a request until the name and a 64-hex key are valid.
    const add = d.getByRole("button", { name: "Add device" }) as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    await userEvent.type(d.getByLabelText(/^Name/), "Laptop");
    await userEvent.type(d.getByLabelText(/Public key/), "ab".repeat(32));
    await userEvent.click(d.getByRole("checkbox", { name: "notify" }));
    await userEvent.click(add);
    expect(core.requests).toEqual([`device:Laptop:${"ab".repeat(32)}:notify:30`]);
    await userEvent.click(d.getByRole("button", { name: "Revoke Tablet" }));
    expect(core.requests[1]).toBe("revoke:dev-fedcba9876543210");
    expect((await axe.run(container)).violations).toEqual([]);
  });
});

describe("Google connection (TEST-UX-905)", () => {
  it("signs in per service, shows only fixed words and text, and never receives an address or a token", async () => {
    at("apps");
    const core = new FakeCore();
    const { container } = setup(core);
    const g = within(await screen.findByRole("region", { name: "Google connection" }));
    expect(g.getByText(/never sends mail and never deletes anything/)).toBeTruthy();
    // Not signed in: sign-in buttons only, and nothing to read yet.
    expect(g.queryByRole("button", { name: "Show unread mail" })).toBeNull();
    await userEvent.click(g.getAllByRole("button", { name: "Sign in" })[0]);
    expect(core.requests).toContain("google-begin:gmail");

    core.googleNow.services = [
      { service: "gmail", connected: true, state: "connected" },
      { service: "calendar", connected: false, state: "sign-in was cancelled" },
    ];
    await userEvent.click(g.getAllByRole("button", { name: "Sign in" })[0]);
    expect(await g.findByText("sign-in was cancelled.")).toBeTruthy();
    await userEvent.click(await g.findByRole("button", { name: "Show unread mail" }));
    expect(await g.findByText("3 unread in the inbox.")).toBeTruthy();
    expect(g.getByText("Ann <b>x</b>")).toBeTruthy();
    expect(container.querySelector("b")).toBeNull();
    await userEvent.click(g.getByRole("button", { name: "Disconnect" }));
    expect(core.requests).toContain("google-disconnect:gmail");
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("shows each service with its own colour, what it allows and how many sign-ins are done", async () => {
    at("apps");
    const core = new FakeCore();
    core.googleNow.services = [
      { service: "gmail", connected: true, state: "connected" },
      { service: "calendar", connected: false, state: "waiting" },
      { service: "calendar_write", connected: false, state: "sign-in was cancelled" },
      { service: "mail_compose", connected: false, state: null },
    ];
    const { container } = setup(core);
    const g = within(await screen.findByRole("region", { name: "Google connection" }));
    expect(g.getByText(/Step 2 of 2: sign in to the services you want\. 1 of 4 signed in\./)).toBeTruthy();
    expect(g.getByText("Signed in").className).toContain("pill-ok");
    expect(g.getByText("Waiting for you in the browser").className).toContain("pill-warn");
    expect(g.getByText("Sign-in failed").className).toContain("pill-bad");
    expect(g.getByText("Not signed in").className).toContain("pill-idle");
    expect(g.getByText(/Nothing is ever sent\./)).toBeTruthy();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("asks for the client keys first", async () => {
    at("apps");
    const core = new FakeCore();
    core.googleNow.client = false;
    setup(core);
    const g = within(await screen.findByRole("region", { name: "Google connection" }));
    expect(g.getByText("Save both Google client keys first, or load the file Google gave you.")).toBeTruthy();
    for (const b of g.getAllByRole("button", { name: "Sign in" })) expect((b as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("Deciding an ambiguous task (TEST-WORKFLOW-002)", () => {
  it("lists a task that was cut off mid-effect and sends the owner's choice, nothing else", async () => {
    at("workflows");
    const core = new FakeCore();
    const view = fromSnapshot(snapshot({ reconciliations: [{ id: "rec-1", task_id: "abcdef12-0000", reason: "effect intent recorded without a result" }] }));
    const { container } = render(<ControlCenter bridge={core} view={view} onBack={() => {}} onCancel={() => {}} />);
    const r = within(await screen.findByRole("region", { name: "Waiting for your decision" }));
    expect(r.getByText(/will not repeat it on its own/)).toBeTruthy();
    await userEvent.click(r.getByRole("button", { name: "Give up on abcdef12" }));
    await userEvent.click(r.getByRole("button", { name: "Run abcdef12 again" }));
    await userEvent.click(r.getByRole("button", { name: "Mark abcdef12 as done" }));
    expect(core.requests).toEqual(["reconcile:rec-1:fail", "reconcile:rec-1:retry", "reconcile:rec-1:happened"]);
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("shows nothing when no task waits", async () => {
    at("workflows");
    setup(new FakeCore());
    await screen.findByRole("region", { name: "Workflows" });
    expect(screen.queryByRole("region", { name: "Waiting for your decision" })).toBeNull();
  });
});

describe("TEST-UX-906 one pop-up confirms a save, and each key has a guide", () => {
  it("shows a dismissible pop-up after saving a key and a guide beside Save key", async () => {
    at("keys");
    const { container } = setup(new FakeCore());
    const k = within(await screen.findByRole("region", { name: "API keys" }));
    expect(k.getAllByText("How to get this key").length).toBeGreaterThan(0);
    await userEvent.type(await k.findByLabelText("Enter key for NVIDIA NIM"), "synthetic-key-123456");
    await userEvent.click(k.getByRole("button", { name: "Save key" }));
    expect(await screen.findByText(/Saved\. The key is stored safely/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/Saved\. The key is stored safely/)).toBeNull();
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("reads the client id and secret from Google's file and rejects anything else", async () => {
    const { parseGoogleClient } = await import("../screens/EnginePanels");
    expect(parseGoogleClient(JSON.stringify({ installed: { client_id: "id-1", client_secret: "sec-1" } }))).toEqual({ id: "id-1", secret: "sec-1" });
    expect(parseGoogleClient(JSON.stringify({ web: { client_id: "a", client_secret: "b" } }))).toEqual({ id: "a", secret: "b" });
    expect(parseGoogleClient("{}")).toBeNull();
    expect(parseGoogleClient("not json")).toBeNull();
  });
});
