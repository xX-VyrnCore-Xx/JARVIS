# Releases

**Current published release: see the newest section below.** From 0.4.23 the release is the Windows installer (ADR-034); from 0.5.0 a native macOS app is attached too (ADR-040); macOS releases up to 0.4.21 are described below. Each macOS release has one disk image, `JARVIS-<version>-macos-arm64.dmg`, plus `SHA256SUMS`, `SHA256SUMS.sig`, `RELEASE` and `sbom.json`. The detached signature covers the checksum manifest; it does not mean Apple notarized the app. A Windows x64 installer is attached separately when its build succeeds. Everything needed to run the macOS app, including the core, workers and helpers, is inside the disk image. The loose files from preview 0.0.1 are superseded.

Distribution terms are proprietary: all rights reserved, with no open-source license granted.

Local builds without the signing key are **unsigned and not notarized** and must not be presented as signed releases. Published macOS releases are signed by the project's release key but are not notarized by Apple; macOS still asks the owner to allow the app. The Windows installer is an unsigned preview with limited features. **How a release starts.** `auto-tag.yml` creates the tag `v<version>` when CI passes on `main` and the workspace version (`Cargo.toml`) has no tag yet, then runs `release.yml` on it. To release: raise the version in a pull request and merge it; nothing is tagged by hand. A merge that leaves the version unchanged releases nothing. (A tag made with the workflow token does not start other workflows, so the run is requested explicitly.)

A real release needs the owner's signing key (D8, [SECURITY-004](../05-security/SECURITY.md)): see [BUILD.md](BUILD.md).

## Release 0.9.0: bigger side menu and card sections, no Dot page, cleaner pop-ups, a richer core, slower cloud models no longer cut off
- **Look:** side menu 19 rem wide with larger entries and separated groups, every section a card, clearer text boxes, pop-ups fade in; the avatar gets a second lattice and a denser particle cloud.
- **Fixes:** what one page says (saved switch, error, dialog) no longer follows you to the next page; cloud (NIM) requests may take up to 55 s instead of 30 s.
- **Removed:** the Dot page from the Control Center on Windows and Mac (its core methods remain).
- **Dashboard (Windows and Mac):** top bar with Overview / Activity / Conversations / Agents / Memory / Settings, status pill, bell, clock; the core on glowing rings; "How can I help you today?" with a prompt box (sends to the first project) and four starting points; softer cards; Updates page (Windows: signed in-app update; Mac: version and the releases page); knowledge on by default in its own folder.
- **Live facts (Windows and Mac, ADR-048):** JARVIS tells the model the date and time on every turn; with the new "Live facts" page switched on (off by default, needs a place from the device, rounded to about 11 km) it also adds the place name you typed and the weather from Open-Meteo, read at most every 15 minutes. Tests: core `realtime` (3 integration, 2 unit), UI TEST-UX-912, Swift decode test.
- **Wake word on Windows (ADR-049):** a new helper `jarvis-wake.exe` (Windows' own offline recogniser, no new dependency) so the Voice switch can work; still off until you turn it on and approve. Not proven: that it hears "Jarvis" on your microphone and language.
- **Mac design pass:** side menu 260 pt with larger entries, a selection bar and dividers between groups; filled text boxes; pop-ups scale in; second lattice on the core; polling pauses while the app is in the background.
- **Mac not compiled here:** the Swift changes were written without a Swift toolchain; only the `macos` CI job compiles and tests them.
- **Not proven:** how any screen looks; that the time limit was the owner's NIM failure; the wake word still cannot work on Windows (no microphone code yet).

## Release 0.8.10: nothing polls while the window is hidden, layout guards, leaner builds
- **Resources:** every refresh timer pauses while the window is hidden or minimised.
- **Look:** guards against text or media pushing the layout sideways and against the page jumping when a scroll bar appears; a clear focus ring in high-contrast mode.
- **Builds:** release builds use thin LTO and strip symbols; debug builds keep line tables only.
- **Not proven:** size and speed gains (not measured), the look of any screen.

## Release 0.8.9: Mac Storage page, calmer and livelier lists, tests that keep motion switchable
- **Mac:** a Storage page like Windows (clear safe leftovers, remove installed voice models, each confirmed).
- **Look:** list items rise in one after another, buttons answer a press, download bars shimmer; all of it stops under reduced motion (tests TEST-UX-908).
- **Not proven:** how any screen looks (no screenshots), the Mac page on a real Mac.

## Release 0.8.8: clear safe leftovers from the Control Center, a hardened HTTPS client, download progress in megabytes
- **Storage page (ADR-047):** sizes of unfinished downloads, old file versions and command results with a confirmed "Clear", plus removal of installed voice models.
- **HTTPS:** one hardened client setup for every outbound connection (https only, no redirects or proxy by default, header cap, timeouts, built-in roots).
- **Downloads:** show "X of Y MB" and offer "Try again" after a failure.
- **Not proven:** the shell build and any screen (CI only); no Mac storage page yet.

## Release 0.8.7: in-app signed updates (ready for the owner's key), a wake word that says what it is doing
- **Updates in the app (ADR-046):** "Check for updates" can install the new version after a confirmation, checking the installer's signature against a key built into the app. The owner's public key (minisign `80F8492630777FA6`) is built in, so this is the first build that can update itself (install it by hand once); the release workflow signs the installer and publishes `latest.json` only when the secret `TAURI_SIGNING_PRIVATE_KEY` exists.
- **Wake word:** the Control Center says whether a wake-word helper exists in this build and whether it is listening now; the switch is disabled when it cannot work (Windows has no helper).
- **Not proven:** the shell code and the install itself (Windows CI only), the helper on a real Mac, any screen.

## Release 0.8.6: one confirmation pop-up, key guides, Google file upload, tools on, a better install window and dashboard
- **Pop-up:** every save or confirm shows one dismissible pop-up (Windows and Mac Control Center) instead of text at the end of each page; errors stay on the page.
- **Key guides:** "How to get this key" beside every "Save key" (Windows). **Google:** load the `client_secret….json` file and JARVIS reads the id and secret itself, never shown (Windows).
- **Tools:** on by default in the app's own empty `workspace` folder inside its data folder; other folders still need your approval. Privacy and consent switches are unchanged (still Off).
- **Install window:** smooth arrow, background that keeps the Finder labels readable. **Windows dashboard:** three columns with the core orb in the middle.
- **Not proven:** the Mac code and the DMG look (CI only), how any screen looks, the Google file upload against a real Google client.

## Release 0.8.5: the window says why the core does not answer, spare models, a grouped Control Center menu
- **Why the core does not answer:** after 6 seconds without a link both apps say why in plain words with the last lines of the core's log (Windows now keeps `core.log` too, it used to throw the core's output away). The Mac window has a "Restart the core" button.
- **NVIDIA models:** a listed model can still answer "not found" on one account, so each tier now has a second choice on the same key: fast `nemotron-3.5-bolt-e4b` then `laguna-xs-2.1`; general `nemotron-3.5-super-vl-120b-a12b` then `nemotron-3-nano-omni-30b-a3b-reasoning`; strong `nemotron-3-ultra-550b-a55b`. The 0.8.3 providers file is replaced (backup `providers.toml.bak`); one you edited is kept.
- **Control Center menu:** pages in five groups (Today, Mind, Actions, Connections, System), with a count on Overview (approvals) and Running work; on Mac the list scrolls and shows safe mode.
- **Not proven:** the cause of a core that does not connect on your computer (the new message will show it), the spare models on your key, the Mac and Windows code outside CI, how the screens look.

## Release 0.8.4: a chat that remembers more, answers whole and shows them formatted
- **More context:** JARVIS sees the newest messages that fit about 3,000 tokens (before: the last 10, cut to 1,500 characters each); a long message keeps its start and its end.
- **Whole answers:** an answer up to 12,000 characters is kept whole (before: cut at 3,000, sometimes inside a code block); a longer one is cut at a paragraph and any open code block is closed.
- **Your notes in the chat:** with "memory may go to the cloud model" on, up to five matching notes are sent as facts, never instructions; sensitive ones never. Off stays off.
- **Cache:** the same plain first question within ten minutes is answered from memory with no tokens; questions about "now" are never cached.
- **Persona:** JARVIS works out your real goal, checks the premise and ends with the one risk or next step that matters.
- **Mac:** replies show headings, lists, tables, code with a Copy button and quotes instead of raw `**` and `|`. **Windows:** tables, headings and lists are styled more clearly.
- **Not proven:** any of it with a real model, the Mac code on a Mac (compiled only by CI), how the screens look.

## Release 0.8.3: NIM models that work, and slow models no longer starve the others
- **New default models** (measured with a real NVIDIA key): fast `nemotron-3.5-bolt-e4b`, general `nemotron-3.5-super-vl-120b-a12b`, strong `nemotron-3-ultra-550b-a55b`. The old fast model answered 404 and the old strong one took up to 53 s.
- **Orchestrator:** each model except the last gets at most 25 s, so a slow one cannot use the whole deadline; agent deadline 60 s; answers up to 2048 tokens; the connection test asks for 256 tokens (the model's reasoning used up the old 16).
- **Existing installs** get the new providers file when theirs is still the old default (Windows: identical file; Mac: names all three old models); the old one is kept as `providers.toml.bak`. A file you edited is left alone.
- **Not proven:** the new defaults after the change with a real key (the test key could not be reused), the Windows/Mac migration outside CI.

## Release 0.8.2: JARVIS acts by itself on safe things, and AI analytics
- **Acts by itself on safe things (ADR-045):** a switch in the Dot tab (off by default). When on, a reminder or a remembered fact that a background pass proposes is done at once, announced as a "Done" note and recorded in the tool audit; at most 10 a day. Calendar, mail and everything else still wait for your approval.
- **AI analytics:** a new page in both apps shows tokens in and out by period, model and agent, what the same tokens would cost at Claude's list prices (Fable 5.2, Opus 5.5, Sonnet 5.5, Haiku 5.5, Haiku 4.5), a cost with the same routing, a 30-day projection and a monthly budget you set (it limits nothing). The cloud path itself is free credits: these are estimates of what it would cost, from list prices of 2026-11-03 without caching or batch discounts.
- **Orchestrator:** requests for code, debugging and design go to the strong model; Dot's background passes try the general model first.
- **NIM model ids unchanged** (could not be checked without your key).
- **Not proven:** the figures with a real key, the Mac pages on a real Mac, the automatic actions with a real model.

## Release 0.8.1: Mac icon, install window and visible core start problems
- **Mac app icon:** the app now carries the same icon as the Windows app (it had none in 0.8.0).
- **Install window:** the disk image opens with the app on the left, a shortcut to Applications on the right and an arrow between them, so dragging is obvious. The `macos` CI job mounts the image and checks the shortcut, the window layout, the signature, the icon and the core inside.
- **Core start problems are visible:** the core's output goes to `~/Library/Application Support/JARVIS/core.log`; when the core cannot start or stops, the window says so in plain words with its last lines, and the app starts it again up to three times. This does **not** fix the cause of an unreachable core on the owner's Mac, which is not known yet; it makes the cause visible.
- **CI:** the manual checkout now authenticates with the job's read-only token (the repository is private).
- **Not proven:** how any of this looks or behaves on a real Mac, the disk image on a real Mac, the Windows installer on a real PC.

## Release 0.8.0: Dot, a background assistant that leaves notes, and a calmer look
- **Dot (ADR-044):** a tab in both apps with an inbox of plain-text notes. Due reminders announce themselves (Windows shows a fixed-text banner "A reminder is due"; the Mac page shows them when opened). A read-only background pass can look at the calendar, mail and memory sources **you switched on** and leave one suggestion; it runs only when proactivity is configured, at most 8 times a day and one agent at a time. A note may propose one action (reminder, calendar event or memory item): it turns into the usual approval, with the exact action shown, only after you press a button; mail drafts are never proposed this way. You can name Dot. Nothing is changed, sent or saved without your approval.
- **Looks and connections:** the Google panel shows each service's state and a "Step 2 of 2" line; the GitHub panel shows a state pill and one row per repository; the Windows chat keeps its composer in reach, with a hint and a clearer empty state. Both apps follow the same wording.
- **Windows installer:** uninstalling now also stops the background core processes first (the smoke test had found them left running). Root cause inferred, not reproduced.
- **Proof:** every slice has its own tests and CI run; see `docs/08-planning/EVIDENCE_M10.md`. **Not proven:** real model behaviour on a real calendar or mailbox, how any of it looks on a real PC or Mac, the Windows banner on a real desktop, opening the disk image on a real Mac. No native Mac notification for reminders yet.

## Release 0.7.1: tools, skills and a personal assistant for JARVIS
- **Agent tools:** pure helpers `clock.now`, `calc.eval`, `text.stats`, `unit.convert`, `regex.test`; `calendar.list`; effects that always wait for your approval of the exact action: `memory.remember`, `reminder.set`, `calendar.create`, `mail.draft` (a draft only, **JARVIS never sends mail**); `mail.search` and `mail.read` (mail is data, never orders). New role `assistant` (no files, programs or windows). ADR-043 (accepted, locked). Proof: scripted-model tests (approve, decline, refusals, injection text, narrowing), role-policy evaluation, clippy, vitest 264, `jarvis-check all`.
- **Skills:** six starter recipes (summarise a folder, compare two documents, daily briefing, reply draft, tidy a folder with moves only, explain a project) that run with a role cut down to the tools they need.
- **Privacy switches:** calendar events and mail text reach the cloud model only if you switch them on (Agent screen on Windows; each asks for your approval); open reminders are listed there too.
- **Google:** two new optional sign-ins, "Calendar (add events)" and "Gmail (drafts)". Google has no draft-only permission, so the Gmail one technically also allows sending; JARVIS calls only the draft endpoint (tested) and has no send tool.
- **Mac download is a disk image:** `JARVIS-0.7.1-macos-arm64.dmg` (open it, drag JARVIS onto Applications, then right-click, Open the first time) with its `.sha256`; it replaces the `.zip` of 0.5.0 to 0.7.0. Proof: the `macos` CI job builds and verifies the image. Not proven: opening it on a real Mac.
- **Windows and Mac:** pill buttons and hover effects; the Windows Agent screen gains Skills, Reminders, Calendar and Mail boxes; the Mac Connections page names the four Google services. The wake word now ignores filler words and a repeat within four seconds.
- **Not built:** `mac.open`, `mac.keys` (need native Mac code). Reminders appear in the app but do not notify at their time.
- **Not proven:** any real Google account, real model behaviour, how the new boxes and buttons look on a real PC or Mac, the microphone and wake word on a device.

## Release 0.7.0: programs run on the Mac, in a sandbox
- **macOS (native app):** the Commands page now works. The core starts programs through a sandboxed runner (`JARVIS.app/Contents/Helpers/JarvisRunner.app`, App Sandbox, ADR-042): only system programs (`/bin`, `/usr/bin`, `/sbin`, `/usr/sbin`; run a script with `/bin/sh script.sh`), on a copy of the working folder, no network, changes written back only if you tick the box and approve. Dangerous names (sudo, diskutil, launchctl, osascript, dd and similar) are refused. If the runner is missing or not sandboxed, the core refuses and runs nothing. Proof: `macos` CI (runner assertions in the real App Sandbox; core plus signed runner through `proc_approval`; app assembly). Evidence: `docs/08-planning/EVIDENCE_M10.md`, ADR-042 R-1/R-2.
- **Chat and agent:** the chat prompt now has answer-first format rules (bold key fact, tables, numbered steps, code blocks), a rule for unexpected situations and three short examples; the agent instruction names the real computer (Mac or Windows PC). Proof: unit test on the prompt rules and size; agent and chat tests pass. Not proven: how much real answers improve (needs a real model call, not made).
- **Mac avatar:** the orb now breathes (slow at rest, faster while working, wide when attention is needed, still on error) and its ring turns while the core works; it stays still with Reduce motion on. Proof: `OrbMotionTests` and the Swift build in `macos` CI. Not proven: how it looks on a real Mac.
- **Windows HUD:** the measured loads (CPU, RAM, SSD, GPU) get small trend lines, and a bar turns red at 85 percent or more. Proof: `spark.test.tsx` and the full `vitest` run (260 tests), `tsc` clean. Not proven: how it looks on the owner's PC.
- **Windows:** no other functional change; version bump.
- **Not proven:** how any SwiftUI page looks on a real Mac, real model answers, voice, Google sign-in, Keychain saving through the app, Gatekeeper behavior, running the form by hand on a real Mac. Unsigned for Apple (right-click, Open); compare with `.sha256`.
- **Still open:** Apple code signing, an accessibility ADR, the Mac avatar, chat voice on the Mac.

## Release 0.6.0: the macOS app gets its Control Center
- **macOS (native app):** besides the Core interface, the app now has a **Control Center** that follows the Windows layout: Overview, Conversations (projects and chat), Appearance (four themes), the six engine pages (Knowledge, Tools, Workflows, Agents, Learning, Devices), Files, Commands, Delegate, Voice, Connections (Google, mail, calendar, GitHub), and on the main screen the System, Agents, Goals and Projects panels (no longer placeholders). Proof: `macos` CI (Swift tests plus `Live*` tests against a real `jarvisd`). Evidence: `docs/08-planning/EVIDENCE_M10.md`, C-3 to C-9.
- **Honest limits on the Mac:** programs do not run (the core refuses them off Windows; the isolation boundary of ADR-040 is not built, so the Commands page says so and offers no form). Not ported on purpose: text size, reduce motion, and the web-host, screen-text, memory-to-cloud and denied-program switches. Unsigned for Apple (right-click, Open); compare with `.sha256`.
- **Windows:** no functional change; version bump only.
- **Not proven:** how any SwiftUI page looks on a real Mac, real model answers (no cloud key used), voice downloads, speech recognition, wake word, Google sign-in, Keychain saving through the app, Gatekeeper behavior.
- **Still open (need owner decisions):** the App Sandbox/XPC isolation ADR and spike, Apple code signing, an accessibility ADR, the Mac avatar (simple orb), chat voice on the Mac.

## Release 0.5.0: the agent on Windows, the interface of slice 9, and the native macOS app comes back
- **Windows (installer, unsigned preview):** everything listed below under "Included in 0.5.0" (files tool, isolated commands, the agent loop with roles, web reading, reading window text) plus: acting on windows and the click frame (slice 8b/9), the mood-tinted interface and tray state (slice 9), the agent's memory search with the owner's switch (slice 10-1), and the agent evaluation gate (slice 10-2). Proof: CI on Windows (`ci`, `windows-installer`). **Not proven:** the owner's own PC (web fetch, window actions, keys).
- **macOS (new, ADR-040):** `JARVIS-0.5.0-macos-arm64.zip` is a native SwiftUI app that carries its own core (`jarvisd`, `jarvis-worker`) and shows the **Core interface only**: status, activity, notices, decisions (Allow/Deny) and cancel. It follows the Windows layout. It has no Control Center, workspace, chat, voice or cloud settings yet, and System, Agents, Goals and Projects panels are placeholders. **Unsigned for Apple** (ad hoc signature, no notarization, owner decision): macOS will ask you to allow it (right-click, Open). Compare the zip with its `.sha256`. macOS 15 or newer, Apple silicon.
- **Proof for macOS:** the `macos` workflow on macOS 15 runs the Swift tests (envelope golden bytes, state and panels shared with the TypeScript client, client against a real `jarvisd`, live events), the core's IPC tests, assembles this app and checks that the bundled core answers. **Not proven:** how the window looks and behaves for a person (nobody has opened it on a Mac yet), Gatekeeper behaviour, the App Sandbox/XPC isolation (still an open ADR).
- **Fixed on the way:** `jarvisd` refused every connection on macOS (peer identity was not implemented there); a Windows recovery test raced the worker replacement.

## Included in 0.5.0: the agent on Windows (ADR-036 to ADR-039, slices 4 to 8a)
- **Isolation (slice 4):** commands run inside a Windows AppContainer (`jarvis-winsandbox`): no network, only the granted folder and a private TEMP; the grant is revoked when the run ends. The AppContainer TEMP folder is created up front because the system overrides TEMP/TMP.
- **Programs (slice 5):** `shell.run` runs a program only after the owner approves the exact command line (15 minute single-use approval).
- **Agent loop (slice 6a to 6d):** the model answers with one JSON action per step (12 steps, 5 minutes, 20 KiB). Roles: Programmatore, File/System, Ricercatore, Pianificatore, Finanza (analysis only), Game Developer, Game Designer, Cybersecurity (defensive only). The planner can start at most 3 sub-agents, one level deep; each sub-agent has only the tools of its role. Cloud models get local content only where the folder allows it.
- **Web reading (slice 7a, ADR-038):** `web.fetch` reads public pages as plain text (https only, public addresses only, 5 redirects, 1 MiB). Allowed hosts are read directly; anything else, or any run that has seen local content, asks the owner for the exact URL first. Settings page lists the allowed hosts.
- **Looking at windows (slice 8a, ADR-039):** `ui.windows` and `ui.look` read the text of visible windows through Windows UI Automation in a separate helper (`jarvis-uia`). Password fields and secret-looking names are hidden; some programs are always refused. No pixels are read. The text goes to a cloud model only if the owner turns on the Screen switch (off by default, turning it on asks for approval).
- **Not done yet:** clicks, typing and keys (slice 8b), the new interface (slice 9). **Not proven on Windows yet:** everything here is tested on Linux with fakes; the Windows evidence is the CI run and the owner's PC. See `docs/08-planning/EVIDENCE_M10.md`.

## Included in 0.5.0: files tool, read side (ADR-035, slice 3 part 1)
- New tools `fs.read` (UTF-8 text, at most 256 KiB per call, with offset; binary files refused) and `fs.search` (by name or by text; at most 200 results, 8 levels deep, links never followed). Both read-only and risk R0, inside the folders in `tools.roots`.
- Secrets stay locked even inside an allowed folder: `.env*`, `*.pem`, `*.key`, `*.pfx`, `*.p12`, `*.kdbx`, `*.token`, `id_*`, `credentials*`, `.ssh`, `.aws`, `.gnupg`, `.azure`, `.git/config`, browser `User Data`. The check is in the path resolver, so every tool inherits it.
- Changing files: `file.request` (IPC) with `create`, `write`, `move` or `mkdir` checks the request, stages the new content under its SHA-256 and puts the exact change in front of the owner as an approval; nothing happens until the owner grants it, once. At grant the core compares the staged content with the hash that was shown and resolves the paths again. `write` copies the old content to `<data>/trash` first (kept 30 days) and replaces the file atomically; `create` and `move` never replace anything. Every outcome is audited (paths, not content).
- `delete` moves to the Windows Recycle Bin and nothing else (`SHFileOperationW` with undo; fixed local drives only; at most 1,000 items and 200 MB; the shell call lives in the one crate that may use `unsafe`, `jarvis-winpipe`). On other platforms it fails closed. If Windows has the Recycle Bin turned off for a drive it would delete for good, so the approval text says so.
- Folders: `folder.request` (core) asks the owner to allow a folder; the choice is remembered (`tool_roots`, migration 41) and the daemon re-attaches it at start together with `tools.roots`. Whole drives, the home folder itself, system folders and JARVIS's own data folder (or one that contains it) can never be allowed. `folder.remove` takes one away without asking; folders from the configuration are changed in the configuration.
- Interface: a new Files page in the Control Center lists the allowed folders (remove the ones you added), asks to allow a folder, browses, shows a file as plain text, searches by name or text, and asks for create, new folder, replace, move and delete (Recycle Bin). Every change is a request that waits for your approval in Approvals. The window may now call `tool.run`, `file.request`, `folder.request` and `folder.remove` (owner decision of 2026-12-09); `tools.attach`, `task.submit` and the rest stay closed. `fs.list` also reports which names are folders.
- Not done yet in this slice: the per-folder cloud flag (file text is not sent to a cloud model at all yet, because the model cannot call tools until slice 6), Windows evidence for all of it (CI).

## Included in 0.5.0: macOS removed from main (ADR-034, slice 2a: files)
- Archived first: the branch `archive/macos-0.4.21` holds the whole repository as released in v0.4.21 (all macOS code, helpers and scripts).
- Removed from `main`: `native/` (the Swift helpers: thermal, screen, wake word, microphone, uninstaller, Swift worker), `assets/dmg/`, `scripts/build.sh`, `ci-sign.sh`, `make-dmg.sh`, `launchd-smoke.sh`, its signing test, and the workflow `release.yml`; the three Rust tests that needed the Swift programs (the Swift worker, the screen helper's self-test, the thermal helper against `pmset`).
- Slice 2b, first part: removed the launchd agent (`launchd.rs`, its test, the `jarvisd service` command), the macOS peer-credential branch of the IPC transport, the Dock-icon reopen event and the macOS `open` calls; the release page and links now open through one shared opener (`rundll32 url.dll,FileProtocolHandler` on Windows), so `update.open` works on Windows too (it did nothing there before).
- Slice 2b, second part: removed the macOS-only voice input (`microphone.rs`, `whisper.rs`, the daemon block that wired them, the Whisper catalogue entry and `whisper_model`) and the shell's `--mic-helper` argument. `recognition_ready` stays in the model list and is `false` until a Windows recogniser exists.
- Not removed yet (rest of slice 2b): the macOS-only code paths inside the Rust crates (Keychain, `sandbox-exec`, launchd, `say`, `pmset`), which are compiled out on Windows and Linux. They are removed one crate at a time with the tests green before and after.

## Release 0.4.23: the release moves to Windows (ADR-034, slice 1)
- **Gate:** the workflow `ci` (the one `auto-tag` waits for) now runs a `windows` job (interface, desktop shell tests and lint, the `jarvis-core` tests, pipe/IPC and isolation tests) and a Linux `portable` job (format, lint, the tests of the platform-neutral crates, `jarvis-check`, secret scan, workflow and script tests, the cognition service). Nothing depends on a macOS runner any more. `ci-windows.yml` was merged into it.
- **Release:** `windows-release.yml` builds the installer from the tag, creates the GitHub release if it does not exist, attaches `JARVIS-<version>-x64-setup.exe` and its `.sha256`, then keeps the newest two releases. `auto-tag` starts it. The installer is still an unsigned preview.
- **macOS:** `mac-preview.yml` builds the interface only (no core, demo data, ad hoc signature) and attaches `JARVIS-<version>-macos-preview.zip` to the release, to look at the graphics. It gates nothing and may fail without consequence. The old `release.yml` is no longer started by anything and is removed with the macOS code (slice 2).
- Not verified here: all of the new workflow runs; the first real evidence is the CI run of this change and the release after it.

## Release 0.4.22: appearance, command palette, code copy, models panel
- **Appearance** (Control Center, new page): choose the theme (Dark, Midnight, Light, High contrast) or follow the system's light/dark setting, change the text size (80 % to 200 %) and reduce motion. The choices apply at once and stay on this computer. The themes and the scale already existed in the code but had no screen.
- **Command palette:** Cmd+K (Ctrl+K on Windows) opens a search box from anywhere: go to JARVIS, the Workspace or any Control Center page, switch theme, change the text size or motion. Nothing runs until Enter or a click.
- **Code in answers** has a Copy button and shows its language.
- **Overview** has a Models panel: which models answer, for what, and how many answers worked or failed.
- Interface only (shared by macOS and Windows): no core, permission, network or cost change; no new dependency. Nothing was added to the parity ledger because both platforms get all of it from the same code.

## Release 0.4.21: answers are drawn as Markdown
- JARVIS's answers are stored as Markdown instead of plain text, so headings, lists, tables and code blocks in an answer are drawn properly in the chat (safe rendering as before: HTML is shown as text, nothing is run). Code blocks scroll sideways instead of overflowing.
- Conversation history sent back to the model includes these answers (the filter used to accept only plain-text messages; the new test caught that). Answers saved by older versions stay plain text.
- Links in answers (owner decision of 2026-12-09, a deliberate change to REQ-UX-002): an `http` or `https` link gets an **Open** button. A click shows the address and its domain and asks; only **Open anyway** hands it to the system browser (never inside JARVIS's window); Cancel and Escape open nothing, and focus starts on Cancel. `mailto`, `file`, `javascript` and every other scheme stay text. The core checks the address again (`link.open`: no user name in the address, no spaces or look-alike characters, readable host, at most 2048 characters). Windows uses the default browser through `rundll32`; macOS uses `open`; both are only exercised in CI-built apps, not here.

## Release 0.4.20: Test connection per model, macOS and Windows worked on separately
- Test connection now succeeds when at least one model answers and lists each model that does not, with its reason and a next step; it is an error only when none answers. (Direct check of the old default: NVIDIA answers `410 Gone, end of life on 2026-08-26` for `meta/llama-3.3-70b-instruct`; the new ids pass NVIDIA's key check but chat was not tried without a key.)
- Platform separation (docs/07-engineering/PLATFORM_TEAMS.md): the Windows CI checks are their own workflow `ci-windows.yml`; `ci` keeps only the macOS gate and its name; the Windows installer settings left the shared `tauri.conf.json` (the Windows build script already passes them); `.github/CODEOWNERS` maps paths to owners. No change to the apps' behaviour.

## Release 0.4.19: model orchestrator and a working default model
- Likely cause of the NVIDIA error: the default model `meta/llama-3.3-70b-instruct` is not in NVIDIA's live model list (read from the public `/v1/models` endpoint on 2026-12-09). The default is now three models that share one key: `google/gemma-3-12b-it` (short chat), `nvidia/nemotron-3.5-lightning-30b-a3b` (general), `mistralai/mistral-large-4-1t-a52b` (long or analytical requests). See ADR-033.
- JARVIS picks the model per request by a local rule and tries the others if one fails; the Cloud AI page lists the models; Test connection checks each and names the failing one. Privacy, quotas and the no-money rule are unchanged.
- The app replaces its own old default providers file (keeping `providers.toml.bak`); a file you edited is never touched.
- Not tried against the real NVIDIA service (no key here).

## Release 0.4.18: connectors on the dashboard
- The Overview has a Connectors panel: Cloud AI, Gmail, Calendar and GitHub, each with its state in words and a link to the place that fixes it. The last cloud problem is shown with a next step (add credit, choose another model, check the key, wait, check the connection); the same step is added to the chat error and the Cloud AI page. Unknown reasons get no hint.
- UI only; no core, permission or network change. Message links stay shown as text, not followed (REQ-UX-002); opening them needs an owner decision.
- 0.4.17 (chat workspace) is tagged but its macOS build was cancelled twice by the runner queue; this release includes it.

## Release 0.4.17: chat workspace
- Enter sends, Shift+Enter is a new line, and the Enter that confirms an IME choice never sends (Cmd/Ctrl+Enter still sends).
- A sent message appears at once, marked pending, and "JARVIS is working" is shown until the answer arrives; a failed send keeps the text in the box. The view scrolls to the newest turn.
- Search box filters the open conversation's messages and says how many match; each answer has a Copy button; the time of a message is shown when the core recorded one.
- A conversation picker and a New conversation button: the next message goes to the core without a conversation id, which already creates one (no core change); choosing another conversation sends into that one.
- No change to the core, security or permissions.

## Release 0.4.16: native banners owned by JARVIS
- The menu-bar shell now shows a macOS/Windows banner itself (official `tauri-plugin-notification`) when the number of approvals waiting grows, so the system attributes it to JARVIS and a click opens JARVIS, not Script Editor. Text is fixed ("N approvals waiting"); no task names or paths. No new window permission: the call is made from Rust, the webview capability list is unchanged. `jarvisd --os-notify` (osascript) stays opt-in and off by default.
- Not tried on a real Mac or Windows: the shell builds only in CI. The first banner may need the owner to allow notifications for JARVIS in System Settings.

## Release 0.4.15: fixes from the first trial

Reported after trying 0.4.14; each point is tested here only as far as stated.
- **"Correction was refused. Effectful request requires idempotency_key":** the Correct button called the core without the key every changing call needs. It now sends one (test: the call is refused without a key and answers with one).
- **Script Editor opened when clicking a notice:** macOS attributes banners sent through `osascript` to Script Editor, so clicking one opened it. The core no longer sends them by default; notices stay in the app (Notices, Approvals). `jarvisd --os-notify` brings the banners back. Real banners are therefore gone until a native notification is built.
- **NVIDIA "unexpected provider status":** that message hid the HTTP code. Errors now show the number only (never the body); 402 reads as "payment or credit required" and 410 as "this model is no longer offered, choose another". The real cause of the owner's failure is not known until the number is seen: it is probably 402 or 410, not confirmed.
- **Dashboard:** the side panels start at the same height, line up, and stay beside the core down to a 1024 px window (they used to drop below it at 1280 px).
- Not verified on a real Mac or Windows account.

## Release 0.4.14: text correction, voice and core polish

Built from `main` by the release workflow after CI passes; the notes below say only what was tested.
- **Corrector:** an offline Italian/English rule corrector fixes accents, apostrophes, contractions, repeated small words, punctuation spacing and sentence capitals; links, paths, code and numbers are left alone. It is applied to dictated text and to a new "Correct" button in the chat box, which shows what changed and sends nothing.
- **Dictation:** a sentence now ends after 700 ms of silence (it was 200 ms, which cut sentences at a breath). Dictated text starts with a capital letter.
- **Speech output:** markdown marks, links and code blocks are no longer read aloud. Control Center > Voice can choose the speaking voice and speed and preview a voice (the window can change only these two, never the cloud fallback).
- **Core picture:** more depth (two glow layers, floating motes, lit core, reflections, smoother colour changes); reduced motion is still respected. Narrow windows show the core first with the panels scrolling below.
- **Recognizer:** Whisper now decodes with beam search (size 5), blank suppression and a fixed initial prompt that spells "Jarvis"; the language is still detected from the audio. It compiles on macOS CI, but accuracy and speed (beam search is slower than greedy) were not measured.
- Not verified: dictation and voice choice on a real Mac, any real Windows account. The macOS release is signed but not notarized.

## Release 0.4.13: live system telemetry and task pipeline

Published as the normal GitHub release [v0.4.13](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.13) on 2026-12-07. GitHub lists the signed macOS Apple-silicon disk image, `SHA256SUMS`, `SHA256SUMS.sig`, `RELEASE`, `sbom.json`, and the unsigned Windows x64 preview installer with its `.sha256` file.
- The Overview shows a "System telemetry" panel (CPU, RAM, storage, GPU as measured percentages; "Unavailable" when a reading is missing) and a "Task pipeline" bar splitting running, queued and stopping work, with a link to the running work.
- The first Overview card is renamed from "This Mac" to "Host".
- The core now records `task.running`, `task.requeued` and `task.cancelled` events, and the interface maps the pause/resume events, so a task that is requeued or resumed shows its new state without a manual refresh.
- Not verified on a real Mac or Windows account; the macOS release is signed but not notarized by Apple.

## Release 0.4.12: installer and dashboard polish

Published as the normal GitHub release [v0.4.12](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.12) on 2026-12-07. It contains the signed macOS Apple-silicon disk image and unsigned Windows x64 preview installer.
- The release includes `JARVIS-0.4.12-macos-arm64.dmg`, `SHA256SUMS`, `SHA256SUMS.sig`, `RELEASE`, `sbom.json`, `JARVIS-0.4.12-x64-setup.exe` and its `.sha256`.
- The Windows installer built at 4.92 MiB and passed the tagged `windows-latest` silent install/uninstall, icon, GUI subsystem, process-shutdown and user-data-preservation checks (run 47843981118). Interactive data removal and a real Windows account have not been owner-tested.
- The macOS disk image includes `Uninstall JARVIS.app`. It removes the optional service and moves JARVIS to the Trash; removing application data is opt-in. The live GUI and Trash flow have not been manually verified.
- Dashboard motion is refined, with inactive HUD scanning stopped and reduced-motion preferences respected.
- Windows worker confinement remains disabled pending AppContainer network restrictions (ADR-031). M10 remains open. The macOS release is signed but not notarized by Apple.

## Release 0.4.11: Windows installer polish

Published as the normal GitHub release [v0.4.11](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.11) on 2026-12-07. It contains the signed macOS Apple-silicon disk image and the unsigned Windows x64 preview installer.
- The release includes `JARVIS-0.4.11-macos-arm64.dmg`, `SHA256SUMS`, `SHA256SUMS.sig`, `RELEASE`, `sbom.json`, `JARVIS-0.4.11-x64-setup.exe` and its `.sha256` file. The tagged Windows build (run 47806850969) built a 4.91 MiB installer and passed the install/uninstall smoke test.
- The Windows installer and uninstaller use the project icon and per-user mode. Uninstall closes the running JARVIS process tree without elevation and preserves `%APPDATA%\JARVIS`.
- The desktop executable uses the Windows GUI subsystem; the core and worker are launched without creating console windows.
- A `windows-latest` smoke test passed install, launch, uninstall while running, icon, subsystem and user-data-preservation checks. A real Windows user-account test is still required; AppContainer network confinement is not implemented, so untrusted worker execution remains disabled.
- The macOS release is signed with the project key, not notarized by Apple.

## Release 0.4.10: worker correlation and responsive Control Center

Published as the normal GitHub release [v0.4.10](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.10) on 2026-12-06, after macOS and Windows CI passed. The signed macOS disk image, checksum manifest and signature, release metadata and SBOM are published; the unsigned Windows x64 preview installer and its checksum were attached by a successful Windows release build.
- Worker replies now carry task IDs, preventing concurrent approvals from being attributed to the wrong task; waits time out explicitly and cancellation interrupts the wait.
- The Control Center uses a compact-width top navigation and avoids page-level horizontal overflow, including at 200% text scaling.
- The owner approved the current navy/cyan visual identity (D7) and selected proprietary distribution; these decisions are recorded in the requirements/evidence docs. The macOS release is signed but not notarized. Windows confinement remains disabled pending AppContainer network restrictions (ADR-031).

## Release 0.4.9: Windows confined run path (still off)

Published as the normal GitHub release `v0.4.9` on 2026-12-06. GitHub lists the signed macOS disk image, checksum manifest and signature, release metadata and SBOM; the unsigned Windows x64 installer and its checksum were attached separately.
- `jarvis-security` now has a Windows run path for untrusted code: restricted token, low integrity, job limits, one writable folder, output and exit code captured (`jarvis-winsandbox::run_captured`).
- **It stays refused on Windows**: the sandbox reports itself unavailable until the network can also be cut off (AppContainer, ADR-031 step C), because the project rule is "no network" for untrusted code. Tools and plugins therefore remain off on Windows. A long-lived sandboxed worker is not available on Windows either.
- Verified only by the Windows CI job (new step "Windows confined run path"); not on a real Windows machine.

## Release 0.4.8: Windows worker isolation, step 3 (folders, Administrators group)

Tag `v0.4.8` is created by `auto-tag.yml` after CI passes on main.
- `jarvis-winsandbox`: the Administrators group is deny-only in the worker's token, and `grant_folder` labels one folder "low integrity" so the worker can write there and nowhere else the user owns.
- Still not wired into the core; tools and plugins stay off on Windows. Network confinement (AppContainer) is not done: the worker can still reach the network, and read what the user can read.
- Verified only by the Windows CI job (write denied outside, allowed inside a granted folder), not on a real Windows machine.

## Release 0.4.7: Windows worker isolation, step 2 (restricted token, low integrity)

Tag `v0.4.7` is created by `auto-tag.yml` after CI passes on main.
- `jarvis-winsandbox::spawn_restricted`: the worker starts suspended under a copy of the user's token with all privileges removed and the integrity level set to low, inside the job object of 0.4.6, then runs. Any failure kills it and returns an error (no unconfined fallback).
- Not yet wired into the core (tools and plugins stay off on Windows). Not done: disabling the Administrators group, folder grants, AppContainer/network (step C).
- The job-object tests of 0.4.6 passed on the Windows CI job. The new tests are verified only by the Windows CI job of this release, not on a real Windows machine.

## Release 0.4.6: Windows worker isolation, step 1 (job object)

Tag `v0.4.6` is created by `auto-tag.yml` after CI passes on main.
- ADR-031 (accepted by the owner): Windows worker isolation in steps. This release adds only the first building block, the crate `jarvis-winsandbox` (job object: worker started suspended, killed when the core closes the job, process and memory limits; fails closed).
- Not yet wired into the core: tools and plugins stay off on Windows. Restricted token, low integrity and AppContainer are next steps.
- Verified only by the Windows CI job (two tests); not tried on a real Windows machine.

## Release 0.4.5: project progress

Tag `v0.4.5` is created by `auto-tag.yml` after CI passes on main.
- The Projects panel shows each project's progress as a bar and a percentage: finished tasks out of its tasks. A project with no task still shows its counts. The figure comes from the tasks the owner linked to the project, not from an estimate.

## Release 0.4.4: a greeting for the time of day, long tasks mentioned

Tag `v0.4.4` is created by `auto-tag.yml` after CI passes on main.
- The start-up briefing (only with the proactive switch on) greets for the time of day ("Buongiorno", "Buon pomeriggio", "Buonasera"; "Good morning/afternoon/evening").
- A task that has been running for over 10 minutes is mentioned once, through the usual notice rules (quiet hours, grouping).
- Not tried: on a real Mac (the local time comes from `/bin/date`).

## Release 0.4.3: a stored key is hidden by its exact value

Tag `v0.4.3` is created by `auto-tag.yml` after CI passes on main.
- A key saved in the Control Center (and a provider key already in the Keychain when the cloud path attaches) is now a registered secret: the log and the filter before the cloud hide it by its exact value, whatever its shape. 0.4.2 covered known shapes only.
- The Windows installer of 0.4.2 was attached by the release by itself (the hand-over works).

## Release 0.4.2: provider keys are redacted by shape; Windows installer is started by name

Tag `v0.4.2` is created by `auto-tag.yml` after CI passes on main.
- Logs and the privacy filter now recognise NVIDIA (`nvapi-`) keys, Hugging Face (`hf_`) tokens and the credential after `Bearer`, besides the shapes already covered. Before, such a key reaching a log line or a cloud-bound text would only have been caught if it was a registered secret.
- The Windows installer for `v0.4.0` was not attached: a run started by the workflow token does not trigger `workflow_run`. The release workflow now starts `windows-release.yml` by name, and it can be started by hand for any tag.

## Release 0.4.1: steadier tests, idle core measures nothing

Tag `v0.4.1` is created by `auto-tag.yml` after CI passes on main.
- The core measures CPU, RAM, SSD and GPU only while a window has asked in the last 30 s.
- Two timing tests that failed at random on shared CI runners (versions 0.3.0 and 0.3.2 were never tagged because of them; their changes are part of 0.4.0) now depend on events and wider margins, not on tight clocks.

## Release 0.4.0: Windows installer (preview), measured system load

Tag `v0.4.0` is created by `auto-tag.yml` after CI passes on main.
- A Windows x64 installer (`JARVIS-0.4.0-x64-setup.exe`, per-user, with a `.sha256` file) is attached to the release by its own job ([ADR-030](../09-decisions/ADR-030.md)). It holds the interface and the core. **Unsigned**: SmartScreen will warn. Not available on Windows: sandboxed tools, wake word, screen capture, Piper voice playback, system notifications. If the Windows job fails the macOS release is unaffected and has no Windows file.
- Includes 0.3.3: measured CPU, RAM, SSD and GPU in System status.
- Not tried: anything on a real Windows machine.

## Release 0.3.3 (macOS, Apple silicon): measured CPU, RAM, SSD and GPU

Tag `v0.3.3` is created by `auto-tag.yml` after CI passes on main.
- The System status panel now shows measured CPU, RAM, SSD (data volume) and GPU use as percentages, read from `top`, the memory level, `df` and `ioreg` every 5 s. A reading the Mac cannot give shows a dash, never a guess; with none at all the panel keeps the earlier signals (memory pressure, heat, swap, work).
- Not tried: the readings on a real Mac (the parsers are tested against the documented output formats only; the `ioreg` GPU key exists on Apple silicon and may be absent elsewhere).

## Release 0.3.2 (macOS, Apple silicon): cloud link status

Tag `v0.3.2` is created by `auto-tag.yml` after CI passes on main.
- The core remembers the last working cloud answer (time, speed) and the last problem (time, reason, never a key or reply text) and counts both since the link was attached. Control Center > Cloud AI shows them; the top strip of the core screen has a cloud icon (answered / had a problem / not tried / off).
- Not tried: the real NVIDIA service.

## Release 0.3.1 (macOS, Apple silicon): motion polish

Tag `v0.3.1` is created by `auto-tag.yml` after CI passes on main.
- Panels rise in one after another, a faint scan line crosses them, corner brackets frame them, bars and the health ring ease to new values, goals and notices pop in, screens fade in, a slow grid drifts behind the core. The core itself is unchanged. All of it stops with "reduce motion" (the setting or the system preference).
- Not tried: the animation on a real GPU and screen (checked only in a software-rendered browser at 1672x941).

## Release 0.3.0 (macOS, Apple silicon): dashboard panels, proactive notices

Tag `v0.3.0` is created by `auto-tag.yml` after CI passes on main.
- Core screen: the core is unchanged; around it, as in the mock-up, System health, Agents, Activity, Goals (your own daily list, kept only on this Mac), Projects and Notices, plus a top strip with clock, microphone, speaking and a notices badge ([ADR-029](../09-decisions/ADR-029.md)).
- Proactive: JARVIS reminds you of an approval still waiting (after 5 minutes, then every 15), tells you when a task finishes or fails, and, with the proactive switch on, greets you once at start with what needs attention (Italian or English).
- Not tried: macOS notifications on a real Mac, the layout on your screen.

## Release 0.2.7 (macOS, Apple silicon): console layout, livelier core, visible chat errors

Tag `v0.2.7` is created by `auto-tag.yml` after CI passes on main.
- Core screen as a console: system readouts on the left, the core in the middle (larger, centred), assistant readouts on the right, the Activity list opening over the right side, buttons in a dock below.
- Animated core: soft glow, an equalizer ring that follows speaking, listening, thinking and working, smooth changes between states, and a speech-like pulse while JARVIS talks.
- Chat: when JARVIS cannot answer, the window now says why (key rejected, model not found, no connection, rate limit) and keeps your message in the box; before, nothing was shown. Control Center > Cloud AI has "Test connection" ([ADR-027](../09-decisions/ADR-027.md)).
- Character: calm, courteous, dry wit in moderation, short answers that read well aloud.
- Voice models (ADR-028): Control Center > Voice downloads the Piper engine and an Italian or English voice after your approval (fixed SHA-256, deleted if it does not match); JARVIS then speaks with it by itself, else with the macOS voice. Answers are now spoken (before, no speaker was attached); chat has "Read answers aloud".
- Wake word: ignores JARVIS's own voice, accepts close mishearings of the name, picks your language. Approvals can be decided inside the Control Center.
- Not done: speech recognition with whisper.cpp (later). Not tried: the real NVIDIA service, the Piper program on a real Mac, the Swift helper.

## Release 0.2.6 (macOS, Apple silicon): update notice

Tag `v0.2.6` is created by `auto-tag.yml` after CI passes on main.
- Control Center, Overview: "Check for updates" asks GitHub (read only) whether a newer release exists and offers to open the release page. **The app does not install updates or restart by itself** ([ADR-026](../09-decisions/ADR-026.md)): you download the disk image. Not tried against the real GitHub API.

## Release 0.2.5 (macOS, Apple silicon): experimental wake word

Tag `v0.2.5` is created by `auto-tag.yml` after CI passes on main. Same format, signing and limits as 0.2.4.
- **Wake word "Jarvis" (experimental, off by default)** ([ADR-025](../09-decisions/ADR-025.md)): Control Center, Devices page, switch "Listen for Jarvis": switching on only asks, you approve it in Approvals, then macOS asks for microphone and speech-recognition permission the first time. Speech is recognised on the Mac only; what you say after "Jarvis" is answered in the project "Voice" (text, not spoken aloud: no speaker is installed in this build).
- **Not tested on a real Mac by the developer.** If the switch does nothing or macOS shows no prompt, tell me what you see.
- Not in this release: in-app installation of updates ([ADR-026](../09-decisions/ADR-026.md)).

## Release 0.2.4 (macOS, Apple silicon): Cloud AI works with the key alone

Tag `v0.2.4` is created by `auto-tag.yml` after CI passes on main (the same path that created `v0.2.3`). Same format, signing and limits as 0.2.3.
- **Cloud AI** ([ADR-024](../09-decisions/ADR-024.md)): the app writes its default settings on first start and no quota step is needed, so **a real answer needs only your NVIDIA key** in the Control Center (see [CLOUD_AI.md](CLOUD_AI.md)). Answers can be up to 1024 tokens, with a fixed system instruction; long ones are shortened instead of refused. Up to 10 earlier turns of the conversation are now sent too (your yes of 2026-12-05).
- The default model id `meta/llama-3.3-70b-instruct` is not verified against the live catalogue; the first real answer is the test.
- Not in this release: wake word, in-app installation of updates ([ADR-026](../09-decisions/ADR-026.md)).

## Release 0.2.3 (macOS, Apple silicon): Control Center pages, typed chat

Tag `v0.2.3` is created by `auto-tag.yml` after CI passes on main (first real use of that path). Same format, signing and limits as 0.2.2.
- **Control Center**: one page per section with an icon, instead of one long page.
- **Chat**: a typed message now gets an answer from the core (`conversation.say`); before it was only stored. The app passes `config/default.toml` and `config/providers.toml` from its support folder to the core and gives a conversation turn up to 65 s. A real answer still needs the Cloud AI setup in [CLOUD_AI.md](CLOUD_AI.md); without it the core says that no language model is installed.
- **Not in this release**: wake word (no engine exists yet), in-app installation of updates ([ADR-026](../09-decisions/ADR-026.md)).
- Untested on a real Mac until you try it.

## Release 0.2.2 (macOS, Apple silicon): reconciliations, a clearer Control Center, Windows groundwork

Built by `release.yml` from tag `v0.2.2` (created by the owner in GitHub; tag pushes are blocked from the development session). Same format, signing and limits as 0.2.1.

What is new for the macOS app:
- **Reconciliations.** A task whose outcome is unclear can be resolved from the Control Center (`reconciliation.resolve`); the core refuses an unknown or already closed one.
- **Workflows.** A finished workflow sends a notice with fixed words only, and a resumed run is checked again before it continues.
- **Tools.** A path that changes while a tool runs (a link swapped after the check) now discards the result instead of using it.
- **Control Center.** A "Needs your attention" list at the top of the overview (pending decisions, open problems, Cloud AI not ready, no autonomy limit set), each with a link to the section that fixes it; the earlier layout polish; a rewritten README.

Not visible in the app but part of this release: the Windows groundwork described in [WINDOWS.md](../06-platforms/WINDOWS.md) (portable crates, a named-pipe channel, a Credential Manager key store, drive paths in the policy, a parent-process watch; ADR-020 to ADR-022). **There is no Windows installer**, and the core has not been started on a real Windows machine.

What has not been tried: the same list as 0.2.1 (Keychain, a real GitHub token, a real Google account, the browser sign-in, a real display with a GPU), and nothing of the Windows work on a real Windows machine.

## Release 0.2.1 (macOS, Apple silicon): connections, approvals and a livelier core

Published 2026-12-05 by `release.yml` from tag `v0.2.1` (merge commit `10aa278`, CI green on the same commit). The first run built and signed but could not publish because a release had been created by hand; after that release was deleted and the workflow was run again on the tag, the release holds `JARVIS-0.2.1-macos-arm64.dmg`, `SHA256SUMS`, `SHA256SUMS.sig`, `RELEASE` and `sbom.json`. Signed, not notarized.

What is new:
- **Control Center.** Sections for knowledge, tools, workflows, agents, learning, devices, cloud AI, API keys and connections ([CONNECTIONS.md](CONNECTIONS.md)). Keys are typed there and go only to the macOS Keychain.
- **Read-only connections.** GitHub (your repositories), Gmail (unread count, sender and subject, never the text) and Google Calendar (next events), with OAuth (PKCE) through your own Google client. Nothing can be sent, changed or deleted.
- **Approvals.** Adding a paired device and creating an agent are requested from the Control Center and only your approval creates them.
- **Learning from outcomes**, only if you allow it: how tasks and tool calls end, never their content; 90 days; deletable.
- **A livelier avatar**: a bigger, more detailed reactor with state marks, an activity ring and a lean toward the pointer, and a 3D core with an extra dial and a ring at each state change.
- **Spatial.** A mock spatial client that follows the live event stream and a written capability study ([SPATIAL_SPIKE.md](../06-platforms/SPATIAL_SPIKE.md)). No headset or real client exists yet.

What has not been tried: the Keychain, a real GitHub token, a real Google account, the real browser sign-in and a real display with a GPU. The release is signed with the project key and not notarized.

## Release 0.2.0 (macOS, Apple silicon): cloud answer path and overview

Built by `release.yml` from tag `v0.2.0`. What is new: the cloud answer path to NVIDIA NIM on free credits only (see [CLOUD_AI.md](CLOUD_AI.md); no call has been made against the real service and no key is shipped), the Control Center overview (core state, work, decisions, problems, autonomy, memory, this Mac, cloud AI and free credits used), and the devices, delegation and free-credit engines as libraries. `SHA256SUMS` now lists only files that are uploaded (`RELEASE` and `sbom.json` are uploaded too). Still signed with the project key, not notarized. Checks run before tagging: format, clippy and the targeted tests of the changed crates, `jarvis-check all`, the interface tests (135) and the shell tests; the full `scripts/check.sh` was started twice and not allowed to finish (see EVIDENCE_M10).

## Release 0.1.0 (macOS, Apple silicon): the first official release

Published 2026-12-04 by `release.yml` from tag `v0.1.0` (commit `c88848f`, CI green on the same commit), after two earlier attempts that built and signed but failed the one-installer count and a macOS `wc -l` padding bug (fixed in `8e3b02a`). Checked from the published page, not from the build log:
- **One installer.** The release holds exactly one image, `JARVIS-0.1.0-macos-arm64.dmg` (6.2 MB), plus `SHA256SUMS` and `SHA256SUMS.sig`. It is a normal release, not a pre-release.
- **Hash.** `shasum -a 256` of the downloaded image equals the line in `SHA256SUMS` (`4848e155…d70c`).
- **Signed, not notarized.** `SHA256SUMS.sig` is made with the project key (public key in the repository variable `JARVIS_TRUST_PUBLIC_KEY`, the same one printed from `~/jarvis-release.key`). macOS still asks the user to allow the app because there is no Apple Developer ID.
- **Retention.** After the run the page lists `v0.1.0` and `preview-0.0.2` (two releases); `preview-0.0.1` and its tag were deleted by `prune-releases.sh`.
- **Defect found, fixed for the next release.** `SHA256SUMS` also lists `RELEASE` and `sbom.json`, which were not uploaded, so `jarvis-check verify` on the downloaded files reports them missing (the image hash and the signature are fine). `release.yml` now uploads both; the 0.1.0 page is unchanged, because replacing signed assets was not asked for. Until a next release, check the image against `SHA256SUMS` by hand.
- **Still an owner action:** back up `~/jarvis-release.key` (GitHub secrets cannot be read back). Windows: no installer until M9.

## Preview 0.0.2 (macOS, Apple silicon): the single installer

Built on 2026-12-02 with `JARVIS_PACKAGE_ALL=1 scripts/build.sh` (see the commit named on the release page). The checks the script ran: dependency gate, CycloneDX SBOM (also inside the app), secret scan of the release directory, manifest, verification and the evaluation gate against the committed baseline; the full local gate `scripts/check.sh` passed on the same tree.

**What the image holds** (5.9 MB): `JARVIS.app`, a shortcut to Applications and a short "READ ME FIRST" text. Inside the app, next to its own executable: `jarvisd` (the core), `jarvis-worker`, `jarvis-swift-worker`, `jarvis-thermal`; and `Contents/Resources/sbom.json`.

**How it works.** Drag `JARVIS.app` to Applications. When it opens, the app starts its bundled core (`jarvisd --exit-with-parent`, data in `~/Library/Application Support/JARVIS`) unless a core already answers on the socket, and the core stops when the app does. This was checked by installing from the mounted image into a scratch home directory: the app started the core and a worker, and killing the app with SIGKILL left no process behind. To keep the core running in the background instead, an owner action: `/Applications/JARVIS.app/Contents/MacOS/jarvisd service install --yes`.

### What this preview is not
- **Not signed or notarized.** macOS will refuse to open the downloaded app. Check the image against `SHA256SUMS`; only if you trust the source, remove the quarantine flag with `xattr -dr com.apple.quarantine /Applications/JARVIS.app` (this turns off a protection for that one app).
- **Not feature complete.** There is no real language model, speech recognizer, wake word or neural voice (decisions D1, D4, D10, D11 are open): the interface and the core run on stand-ins and the system voice. Voice input, the microphone and screen capture are tested only on synthetic input, and no capture permission has ever been granted on a real machine.
- **Window not driven by a person.** The installed app was launched and its core confirmed running, but nobody used the window in a display session (UX-001 stays `partial`).
- **Not a Windows build.** The core uses Unix sockets, the Seatbelt sandbox, launchd and the macOS Keychain, none of which exist on Windows; the specification places Windows packaging at M9, with native adapters (named pipes, a Windows sandbox, Credential Manager). Building it now would produce something that cannot run, so no Windows installer exists.
- **Not an update channel.** The signed-update path (`jarvis-check update`) is tested but nothing has been published to update from.

### Making an official (signed) release
Official means signed with the project's own key; it does **not** mean notarized, which needs an Apple Developer ID the project does not have, so macOS still asks the user to allow the app. Steps, all owner actions (the private key never needs to leave the owner's hands):

0. (If you already have a key file) print its public key with `cargo run -q -p jarvis-check -- pubkey ~/jarvis-release.key`.
1. Create the key on a machine you control: `cargo run -q -p jarvis-check -- keygen ~/jarvis-release.key` (writes a 0600 file outside the repository and prints the public key).
2. In the repository settings add the secret `JARVIS_SIGNING_KEY` (the file's contents) and the variable `JARVIS_TRUST_PUBLIC_KEY` (the public key). **Keep a backup of the key file**: GitHub secrets cannot be read back, and a lost key means a new key and a new trust anchor. With the GitHub command line: `gh secret set JARVIS_SIGNING_KEY < ~/jarvis-release.key` and `gh variable set JARVIS_TRUST_PUBLIC_KEY --body <public key>`.
3. Push a version tag, for example `git tag v0.1.0 && git push origin v0.1.0`. `release.yml` builds, signs, checks that `dist/` holds exactly one `.dmg`, publishes the GitHub release with the image, `SHA256SUMS` and `SHA256SUMS.sig`, and then prunes old releases.

A manual run of the workflow (without a tag) builds and signs but publishes nothing; the files stay as a workflow artifact.

### Retention: at least two releases are always kept
`scripts/prune-releases.sh` keeps the newest two published releases (previews included) and deletes every older one together with its tag, to free space. It never keeps fewer than two (`KEEP` below 2 is refused), never touches drafts, prints what it would delete unless given `--yes`, and deletes nothing if the list cannot be read or understood (`scripts/tests/prune-releases-test.sh`). The release workflow runs it after publishing. Run it by hand with `scripts/prune-releases.sh` (a dry run) or `scripts/prune-releases.sh --yes`.

## Earlier previews
- **Preview 0.0.1** (tag `preview-0.0.1`, commit `d96eb5d`): the same software as ten loose files. Superseded by 0.0.2; its files were removed from the release page.
