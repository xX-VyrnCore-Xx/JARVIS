import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { ControlCenter } from "../screens/ControlCenter";
import { fromSnapshot } from "../core/state";
import { FakeCore, snapshot } from "./fake";

function at(id: string) { window.location.hash = `#sec-${id}`; }

function setup(core: FakeCore) {
  return render(<ControlCenter bridge={core} view={fromSnapshot(snapshot())} onBack={() => {}} onCancel={() => {}} />);
}

/** A core with one folder the owner added and one from the configuration, and a few files in them. */
function withFiles(sep = "/") {
  const core = new FakeCore();
  const root = sep === "/" ? "/Users/o/Work" : "C:\\Users\\o\\Work";
  const j = (...p: string[]) => [root, ...p].join(sep);
  core.toolsNow = { enabled: true, folders: [root], owner_folders: [root], tools: [] };
  core.folders = [j("docs")];
  core.files = { [j("readme.txt")]: "Ciao mondo", [j("docs", "notes.txt")]: "Il budget di <b>marzo</b>\n<script>alert(1)</script>" };
  return { core, root, j };
}

describe("TEST-UX-905 the owner browses and changes files from the Control Center (ADR-035)", () => {
  it("says no folder is allowed yet and asks the owner's approval to add one", async () => {
    at("files");
    const core = new FakeCore();
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    expect(await f.findByText(/No folder is allowed yet/)).toBeTruthy();
    await userEvent.type(f.getByLabelText("Folder to allow (full path)"), "/Users/o/Documents");
    await userEvent.click(f.getByRole("button", { name: "Ask to allow" }));
    expect(core.folderRequests).toEqual(["/Users/o/Documents"]);
    expect(await f.findByText(/waiting for your approval in Approvals/i)).toBeTruthy();
  });

  it("lists the folders, lets the owner remove one they added and never one from the configuration", async () => {
    at("files");
    const { core, root } = withFiles();
    core.toolsNow.folders = [root, "/etc/from-config"];
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    expect(await f.findByText("/etc/from-config")).toBeTruthy();
    expect(f.getAllByRole("button", { name: /^Remove / })).toHaveLength(1);
    await userEvent.click(f.getByRole("button", { name: `Remove ${root}` }));
    expect(core.folderRemovals).toEqual([root]);
  });

  it("browses folders, shows a file as plain text and never builds elements from its content", async () => {
    at("files");
    const { core, root } = withFiles();
    const { container } = setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    await userEvent.click(await f.findByRole("button", { name: `Open ${root}` }));
    await userEvent.click(await f.findByRole("button", { name: "Open folder docs" }));
    await userEvent.click(await f.findByRole("button", { name: "Open file notes.txt" }));
    const pre = await f.findByLabelText("Content of notes.txt");
    expect(pre.textContent).toContain("<b>marzo</b>");
    expect(pre.querySelector("b, script")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    expect(core.fsCalls).toContain(`read ${root}/docs/notes.txt`);
  });

  it("searches by name or by text inside the folder being looked at", async () => {
    at("files");
    const { core, root } = withFiles();
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    await userEvent.click(await f.findByRole("button", { name: `Open ${root}` }));
    await userEvent.selectOptions(await f.findByLabelText("Search by"), "text");
    await userEvent.type(f.getByLabelText("Search for"), "budget");
    await userEvent.click(f.getByRole("button", { name: "Search" }));
    expect(core.fsCalls).toContain(`search text budget in ${root}`);
    await userEvent.click(await f.findByRole("button", { name: "Open file docs/notes.txt" }));
    expect((await f.findByLabelText("Content of notes.txt")).textContent).toContain("budget");
  });

  it("every change is only a request: new file, new folder, replace, move and delete wait for Approvals", async () => {
    at("files");
    const { core, root } = withFiles();
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    await userEvent.click(await f.findByRole("button", { name: `Open ${root}` }));
    await userEvent.type(await f.findByLabelText("New file name"), "nuovo.txt");
    await userEvent.type(f.getByLabelText("New file content"), "ciao");
    await userEvent.click(f.getByRole("button", { name: "Ask to create the file" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "create", path: `${root}/nuovo.txt`, content: "ciao" });
    await userEvent.type(f.getByLabelText("New folder name"), "archivio");
    await userEvent.click(f.getByRole("button", { name: "Ask to create the folder" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "mkdir", path: `${root}/archivio` });
    await userEvent.click(await f.findByRole("button", { name: "Open file readme.txt" }));
    const edit = await f.findByLabelText("Edit content");
    await userEvent.clear(edit);
    await userEvent.type(edit, "nuovo testo");
    await userEvent.click(f.getByRole("button", { name: "Ask to replace the content" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "write", path: `${root}/readme.txt`, content: "nuovo testo" });
    await userEvent.type(f.getByLabelText("Move to (full path)"), `${root}/docs/readme2.txt`);
    await userEvent.click(f.getByRole("button", { name: "Ask to move" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "move", path: `${root}/readme.txt`, to: `${root}/docs/readme2.txt` });
    await userEvent.click(f.getByRole("button", { name: "Ask to move to the Recycle Bin" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "delete", path: `${root}/readme.txt` });
    expect(await f.findByText(/waiting for your approval in Approvals/i)).toBeTruthy();
    expect(core.fileRequests).toHaveLength(5);
  });

  it("joins paths with the separator of the folder (Windows)", async () => {
    at("files");
    const { core, root } = withFiles("\\");
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    await userEvent.click(await f.findByRole("button", { name: `Open ${root}` }));
    await userEvent.type(await f.findByLabelText("New file name"), "x.txt");
    await userEvent.click(f.getByRole("button", { name: "Ask to create the file" }));
    expect(core.fileRequests.at(-1)).toEqual({ op: "create", path: "C:\\Users\\o\\Work\\x.txt", content: "" });
  });

  it("has no accessibility violations", async () => {
    at("files");
    const { core, root } = withFiles();
    const { container } = setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    await userEvent.click(await f.findByRole("button", { name: `Open ${root}` }));
    await userEvent.click(await f.findByRole("button", { name: "Open file readme.txt" }));
    expect((await axe.run(container)).violations).toEqual([]);
  });

  it("lets the owner switch the cloud model on per folder by approval, and off at once", async () => {
    at("files");
    const { core, root } = withFiles();
    core.toolsNow = { ...core.toolsNow, cloud_folders: [] };
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    const box = await f.findByLabelText(`Send results from ${root} to the cloud model`);
    expect((box as HTMLInputElement).checked).toBe(false);
    await userEvent.click(box);
    expect(core.cloudCalls).toEqual([[root, true]]);
    expect(await f.findByText(/Waiting for your approval in Approvals/)).toBeTruthy();
    expect((box as HTMLInputElement).checked).toBe(false);
  });

  it("shows the switch as on and turns it off without asking", async () => {
    at("files");
    const { core, root } = withFiles();
    core.toolsNow = { ...core.toolsNow, cloud_folders: [root] };
    setup(core);
    const f = within(await screen.findByRole("region", { name: "Files" }));
    const box = await f.findByLabelText(`Send results from ${root} to the cloud model`);
    expect((box as HTMLInputElement).checked).toBe(true);
    await userEvent.click(box);
    expect(core.cloudCalls).toEqual([[root, false]]);
  });
});

