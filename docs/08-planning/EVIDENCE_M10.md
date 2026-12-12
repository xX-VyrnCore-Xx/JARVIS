# Evidence — M10 Evolution & Spatial

Actual commands run and results. Mutation checks are not run (owner's request, 2026-12-04). M10 owns REQ-SPATIAL-900, not started. The first work recorded here is for requirements carried to M10 by ADR-018 (AI-GATEWAY-001/002, PRIVACY-001 behaviour), following the owner's decision D2 of 2026-12-04.

## Free-credit quotas and prompt-only cloud egress (AI-GATEWAY-001/002, owner decision D2)

Owner decision: the only cloud provider is NVIDIA NIM, on free credits only (no spending); token and cost monitoring is built here; only the current prompt may leave the Mac, never memory, knowledge, files or personal data. No key is stored and no call has been made: the production transport is still `DisabledTransport`.

- `crates/jarvis-gateway/src/credits.rs` (migration 37: `gw_free_quota`, `gw_free_ledger`): `FreeCredits` wraps the money budget. A provider with a quota row (requests and tokens per day or month) is governed by credits alone: nothing is reserved or charged against money. A provider with no quota is passed to the money budget unchanged, which refuses it by default, so an enabled but unconfigured cloud provider fails closed. The ledger holds counts only, never text, and `view()` gives used and remaining per provider and window for the dashboard.
- `Egress::prompt_only_cloud()` in `crates/jarvis-privacy/src/egress.rs`: to a cloud destination only the system prompt and the current message are sent, never earlier turns. The default policy is unchanged and local destinations keep their context.

| Test | Evidence |
|---|---|
| `free_credits_cap_requests_and_tokens_and_never_touch_the_money_budget` | no quota: money budget asked and refuses; with a quota: reservations carry no money; the token ceiling refuses a request that would pass it; releasing gives a share back; settling with smaller real usage frees the difference; with no reported usage the whole estimate is counted; the request ceiling refuses the fourth call with tokens left; the next day starts clean; a zero quota blocks everything; an unsettled reservation stops counting when its time is up; the money budget was never consulted for the governed provider |
| `prompt_only_cloud_sends_the_current_message_and_never_earlier_turns` | default policy still sends earlier turns; prompt-only sends none and records the size actually sent; local keeps its context; a restricted current message is still refused |

### Gaps (nothing here turns a requirement to `implemented`)
- (resolved below by ADR-019) no HTTPS client existed and cloud could not be enabled without a money limit.
- Nothing in the daemon calls the gateway for conversation yet, and neither the quota nor the prompt-only rule is wired to a running pipeline or shown in the dashboard.
- The credits left at NVIDIA are not read from NVIDIA: the quotas are what the owner sets, and the real free allowance may differ.

### Commands run
`cargo test -q -p jarvis-gateway --test credits -p jarvis-privacy --test egress_prompt_only` (2 tests pass); `cargo test -q -p jarvis-gateway -p jarvis-privacy -p jarvis-store -p jarvis-cognition` (133 pass, 0 fail); `cargo clippy -q -p jarvis-gateway -p jarvis-privacy --all-targets -- -D warnings` (clean).

## HTTPS transport and free-credits-only mode ([ADR-019](../09-decisions/ADR-019.md), owner choices A and flag, 2026-12-04)

- `crates/jarvis-gateway/src/https.rs`: `HttpsTransport` on `ureq` 3.5.2 (rustls, 24 new crates, locked in `Cargo.lock`). Never the default: the daemon keeps `DisabledTransport`. It refuses anything not `https` and not exactly an allowlisted authority, user information, redirects, proxies (the library's default of reading a proxy from the environment is switched off), methods other than GET and POST and responses over 1 MiB; it logs nothing.
- `ai.free_credits_only` in `crates/jarvis-config` and `config/default.toml` (default `false`): when `true`, cloud may be enabled and `budget.monthly_limit` must be exactly 0. Providers without a free quota stay blocked by the money budget at 0.

| Test | Evidence |
|---|---|
| `the_https_transport_refuses_what_is_not_allowed_and_goes_out_directly_when_allowed` | eleven URL shapes (http, another port, user information both ways, look-alike host, host only in the query, backslash, whitespace, ftp, empty) and a disallowed method are refused and the listener on loopback receives no connection; with `HTTPS_PROXY` and `ALL_PROXY` set to a dead address, an allowed request still reaches the listener directly (one connection) and fails only because the listener is not a TLS server |
| `free_credits_only_enables_cloud_without_a_money_limit_and_only_at_zero` | off by default; the flag allows cloud at a zero limit; a positive limit with the flag is refused; without the flag the old rule is unchanged |

### Gaps
- The success path against NVIDIA is untested: tests use loopback only and no key exists. A real call needs the owner's key in the Keychain and an owner run.
- Responses are read whole, so streaming is not used yet; nothing in the daemon wires the transport, the quota or the prompt-only rule into a conversation; the dashboard does not show credits.

### Commands run
`cargo test -q -p jarvis-gateway -p jarvis-config -p jarvis-check` (all pass after `adr-lock` recorded ADR-019); `cargo clippy -q -p jarvis-gateway -p jarvis-config --all-targets -- -D warnings` (clean).

## NVIDIA NIM wired to the daemon (owner: "collega NIM", 2026-12-04)

- `crates/jarvis-core/src/ai.rs`: `Core::attach_cloud_ai` builds the gateway (NIM only, `FreeCredits` over a money budget fixed at 0, `Egress::prompt_only_cloud`, the core's own classifier with its canaries, a transfer record stored before any call) and installs it as the conversation `Responder`. It refuses unless configuration has `ai.cloud_enabled` and `ai.free_credits_only`, `nvidia-nim` is enabled with a model and the official host. `get.ai` reports whether it is ready and exactly what is missing; `set.ai.quota` is the owner's action. `jarvisd` attaches it at start only when the configuration asks, with the Keychain (service `dev.jarvis.keys`) and `HttpsTransport` limited to `integrate.api.nvidia.com`; otherwise nothing changes.
- Desktop: a "Cloud AI" section in the Control Center (state, what is missing, credits used, a quota form). The shell's allowed methods gain `get.ai` and `set.ai.quota`: a change to the shell's security surface, covered by ADR-019's owner approval of the feature, to be noted at the next release. Owner guide: [CLOUD_AI.md](../07-engineering/CLOUD_AI.md).

| Test | Evidence |
|---|---|
| core `the_cloud_answer_path_fails_closed_then_answers_with_only_the_current_message_inside_the_free_quota` (real socket, recorded network fixture) | off by default with the reason, and the default answer is still the honest no-model one; every missing precondition (flags, enabled, model, host, provider id) refuses to attach and sends nothing; attached without key and quota it is not ready, reports both blockers, carries no key, and sends nothing; the owner stores a key and a quota (a bad window and a non-number are refused); two turns of one conversation each leave with the current message alone (the second request holds neither the first question nor the first answer); the quota counts 2 requests and the provider's real 38 tokens; the third turn is refused and nothing more is sent |
| UI (2 new tests, fake bridge) | the off state shows why and offers no quota form; a configured state shows the blockers and the prompt-only note; a non-whole-number quota is refused in the screen without calling the core; a saved quota is shown as used and left and the section turns "Ready"; the existing accessibility and no-markup test still passes |

### Commands run
`cargo test -q -p jarvis-core --test cloud_ai` (passes); `cd apps/desktop && npx tsc --noEmit` (clean) and `npx vitest run` (10 files, 132 tests pass); `cargo clippy -q -p jarvis-core --all-targets -- -D warnings` and in `apps/desktop/src-tauri` `cargo test --locked -q` (3 pass) and `cargo clippy -q --locked --all-targets -- -D warnings` (clean).

### Gaps
- Never run against NVIDIA: no key exists and no call has been made; the model name, the key's Keychain access prompt and the real response shape (including errors) are unverified.
- Turns are answered whole (no streaming) and with no system prompt: the persona waits for the owner's review of `identity.toml` (D4).
- The window and the CLI do not yet show the answer's origin on screen, and the Control Center lists no per-turn history of cloud use beyond the counts.

## Control Center overview and release 0.2.0
- New `screens/Overview.tsx` at the top of the Control Center: eight cards (core, work, decisions, problems, autonomy, memory, this Mac, cloud AI) and a free-credits meter. Every state is written in words, not by colour alone. `overview.test.tsx` (3 tests, one with the axe check) passes; interface tests 135/135, `tsc` clean.
- A flaky wait fixed in `approvals.rs` (`propose_delete` now waits for the result after DONE; 3/3 and 6/6 runs pass).
- Honest gap: the full `scripts/check.sh` was stopped by the owner before it finished (it had passed up to the gateway tests in that run); the targeted checks listed in RELEASES.md were run instead. CI on the pushed commit runs the complete gate.

## Knowledge engine connected to the daemon (first of "connect the engines", owner choice 2026-12-04)

- `jarvis-config`: optional `[knowledge] roots = []` (absolute paths; absent or empty means off, so existing files still load; unknown keys are refused). `config/default.toml` ships it empty.
- `crates/jarvis-core/src/knowledge.rs`: `Core::attach_knowledge` accepts only existing absolute directories (canonicalised) and refuses an empty list; with nothing attached the engine reads nothing. Methods over the authenticated socket: `get.knowledge` (enabled, folders, chunk count, or the reason it is off), `knowledge.sync` (owner action that indexes the authorized folders; it never runs by itself, and as a write it needs an idempotency key) and `get.knowledge.search` (ranked passages with file, chunk id, score and `untrusted: true`). The search is a read, so it is named `get.*`: the IPC contract demands an idempotency key from any method that does not start with `get` (found by the first CI run).
- `jarvisd` attaches the folders listed in `knowledge.roots` at start and prints the result. Nothing is exposed to the desktop shell (its allowed methods are unchanged) and nothing reaches the cloud path, which still sends only the current prompt.
- REQ-KNOWLEDGE-001 and -002 stay `implemented` as before (M6, library tests); this slice adds the daemon connection, not a new status.

| Test | Evidence |
|---|---|
| `knowledge_is_off_without_folders_and_reads_only_the_authorized_one_when_attached` (real core, socket and database; synthetic files) | off by default with the reason, and sync and search are refused; an empty list, a relative path and a missing folder are refused; once attached nothing is indexed and a search finds nothing; the owner's sync adds the file (2 chunks); a search returns the passage with its path and the untrusted mark and nothing from a second folder that was not authorized; an empty query and a limit of 500 are refused; a second sync changes nothing |
| config `knowledge_and_tool_folders_are_off_by_default_and_unknown_keys_are_refused` (renamed when `tools.roots` was added) | default empty; a listed folder is read; an unknown key is refused; a file without the section still loads |

### Commands run
This container cannot build the workspace (`security_framework` is macOS-only), so locally only `cargo test -q -p jarvis-config` (11 pass) and `cargo fmt --all -- --check` (clean) ran, and `jarvis-check secrets --history` could not run (same cause): I scanned the diff by hand for key patterns (none) and the CI result below stands for the rest. CI on macOS, workflow `ci`: first run failed on clippy (`clone` for a slice in the new test), the second on the idempotency rule above, and the third (commit after "Knowledge search is a read") passed the complete `scripts/check.sh`.

### Gaps
- No CLI or desktop screen yet; the shell cannot call these methods (a change to its allowed surface needs the owner's approval and is not made here).
- Only `.md` and `.txt` files up to 1 MiB are indexed (the library's limits); no automatic or scheduled sync; the answer with citations and contradictions (`answer`) and the fact graph are not exposed yet.
- The conversation does not use knowledge: injecting retrieved passages into a local answer is a separate slice, and for the cloud path would need the owner's approval because only the current prompt may leave the Mac.

## Identity, dashboard and disk image (owner request, 2026-12-04)

The owner found the dashboard "basic and meaningless" and asked for a better disk image and an icon with its own identity. The previous icon was a blank dark square (`icon.png`, 2.2 KB).

- **Icon.** `assets/make_brand.py` (Pillow) draws it from code: a navy squircle, a cyan reactor ring of three arcs with an opening at the top, and a geometric J. It writes `icon.png` (1024), `32/128/256/512` sizes, `icon.icns`, the disk-image background (1x and 2x) and the volume icon. `tauri.conf.json` and `scripts/build.sh` now list every size and the `.icns`.
- **Disk image.** `scripts/make-dmg.sh` builds a window with the background, the app and the Applications link placed with an arrow between them, the READ ME below, and the volume icon. If the Finder cannot be scripted (headless runner) or any step fails, it falls back to the previous plain image and says so, so a release is never lost. `scripts/build.sh` calls it.
- **Dashboard.** The Control Center is now a sidebar (brand, six section links, a live state line) and a column of panels; the Overview tiles carry an icon, a status pill written in words (OK, Check, Problem) and a coloured top edge, and the free-credit use is shown as a ring gauge as well as the bar. The main screen gets a brand header, a state chip, a soft glow and rounded action buttons; the avatar's fallback ring now echoes the icon. Everything uses the theme tokens, so the four themes (including high contrast) apply; a narrow window turns the sidebar into a top strip.

| Test | Evidence |
|---|---|
| `brand.test.tsx` (2 new) | the navigation lists the six sections in order and every link points at an element that exists; the page passes the axe check; `icon.png` is a real 1024x1024 RGBA PNG well over the old 2 KB, `icon.icns` has its header, every file named in `tauri.conf.json` exists, and the three disk-image assets exist |
| existing suite | all 11 files pass with the redesign (137 tests), including the stylesheet test that forbids literal colours and pixel sizes (two violations were fixed) |

### Commands run
`cd apps/desktop && pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (11 files, 135 tests before the new file; 137 with it), `pnpm run build` (ok); `python3 assets/make_brand.py`; `bash -n scripts/make-dmg.sh scripts/build.sh` (syntax ok). Screenshots of the main screen and the Control Center were taken with Chromium against the development demo core and looked at.

### Gaps
- `scripts/make-dmg.sh` has not run: this container has no `hdiutil`, `osascript` or Finder. The first run is the next release build; if the styled path fails there, the plain image is produced and the log says "styled build not possible". Icon positions (170, 210), (490, 210), (330, 340) match the 660x400 background; a hands-on look on a Mac is still needed.
- The icon is a first identity drawn from code, not a designer's work; the owner may want to change the mark or colours (edit the constants in `assets/make_brand.py`).
- All three surfaces (Control Center, main screen with its Activity tray, Workspace) now share the new identity.

### Workspace redesign (owner choice, 2026-12-05)
Same shell as the Control Center: a sidebar with the brand, "Back to JARVIS", the project picker and the new-project form; the conversation as bubbles (yours on the right tinted with the accent, JARVIS on the left with a soft glow, system notes centred), a composer panel with a visible Send, and Files and Activity as panels (tasks as cards with a progress bar). Labels, roles and texts are unchanged, so the existing workspace tests pass untouched (12 files, 137 tests, `tsc` clean, `pnpm run build` ok). The development demo core (`#demo`, not in the release build) now keeps projects in memory so the screen can be looked at; a Chromium screenshot with a project, a message and a reply was checked by eye.

### Activity tray redesign (owner choice, 2026-12-05)
The tray on the main screen is a glass panel with a "Recent work" heading; each task is a row with its short id, a status pill written in words (running, done, timed out...) and, when JARVIS started it, "started by JARVIS"; Cancel stays on the right with its accessible name. The existing screen tests (including the axe check of the open tray) pass unchanged: 12 files, 137 tests, `tsc` clean. Checked by eye with a Chromium screenshot against the demo core with one running task.

## Tool registry connected to the daemon (second engine, owner choice 2026-12-05)

- `jarvis-config`: optional `[tools] roots = []` (absolute paths; empty or absent means off, same rules as `knowledge.roots`).
- `crates/jarvis-core/src/tools.rs`: `Core::attach_tools` accepts only existing absolute directories and builds `jarvis_tools::builtin` over them. Methods: `get.tools` (the 20-category catalog with each tool's status, risk and effects, or why it is off), `tool.run` (`{"tool","args"}`; effectful by the IPC contract, so an idempotency key is required) and `get.tools.audit` (the newest records).
- Authorization: a fresh policy engine per call. Only tools that are implemented, read-only and risk R0 receive a grant (owner, scoped to each folder, valid 60 seconds); every other tool fails closed because no approval channel exists for tools yet. Path validation, symlink and `..` refusal, schema checks, deadline and untrusted-result marking are the registry's own and are unchanged.
- Audit: migration 38 `tool_audit` records time, actor, tool, requested target, outcome (allowed, refused, failed) and error code for every attempt; a tool's result is never stored.
- `jarvisd` attaches `tools.roots` at start and prints the result. Nothing is exposed to the desktop shell and nothing reaches the cloud path.
- No requirement changes status: TOOLS-SKILLS-001 stays `implemented`, TOOLS-SKILLS-002 stays `partial` (no sandbox around tool code, no MCP, API or plugin execution).

| Test | Evidence |
|---|---|
| `tools_are_off_without_folders_and_the_read_only_tool_stays_inside_them_with_an_audit_trail` (real core, socket and database; synthetic folders) | off by default with the reason and a run is refused; an empty list, a relative path and a missing folder are refused; the catalog lists 20 tools of which exactly one is implemented (`fs.list`, R0); a run lists names sorted and marks the result untrusted with a trace id; a sub-folder of the root is allowed; a folder outside, a symlink out of the root, a `..` escape, an unimplemented tool, an unknown tool, an extra argument and a missing one are all refused; a run without an idempotency key is refused by the IPC contract; the audit shows 2 allowed and at least 7 refused attempts, all by the owner, and contains no file names from results |
| store migration tests (existing) | up and down through version 38 pass, including "down migrations remove everything they created" |

### Commands run
Locally (the container cannot build `jarvis-core`, see above): `cargo test -q -p jarvis-store -p jarvis-tools -p jarvis-config` (all pass, store 22, tools 5, config 11), `cargo clippy -q -p jarvis-config --all-targets -- -D warnings` (clean), `cargo fmt --all -- --check` (clean). The core test runs in CI on macOS: the first run (commit `efa786c`) compiled and passed every check except the audit count, because an unimplemented tool was classed `failed` instead of `refused`; fixed so that `failed` means the tool ran or was about to run and could not finish.

### Gaps
- Only `fs.list` exists; every other category is declared and refuses with its status. Running anything with side effects needs an approval path for tools, a sandbox around tool code and the owner's decision: not built.
- The Control Center does not show the catalog or the audit yet (the shell's allowed methods are unchanged).
- Skills, the workflow engine and agents do not call this registry yet.

## Knowledge and Tools in the Control Center (owner choice, 2026-12-05)

Owner decision (the choice "show Knowledge and Tools in the Control Center", whose description named the change to the shell's surface): the desktop shell's `ALLOWED` list gains exactly five methods: `get.knowledge`, `get.knowledge.search`, `knowledge.sync`, `get.tools` and `get.tools.audit`. `tool.run` stays closed: the window process cannot run a tool. `knowledge.sync` is effectful and is sent with an idempotency key from the bridge.

- Two panels and two navigation entries. Knowledge: off with the reason, or passages indexed and the folders, "Sync now", a search whose results are plain text with their file (never markup) and the reminder that files are data and stay on the Mac. Tools: off with the reason, or the catalog (tool, risk, effect, status) with how many can run, and the last 20 calls with their outcome and code; no button exists to run anything.
- `TEST-UX-903` (`engines.test.tsx`, 3 tests) and the shell test `the_window_may_look_at_knowledge_and_tools_and_sync_but_never_run_a_tool` (the five are allowed; `tool.run`, `task.submit`, `set.proactive`, `tools.attach`, `knowledge.attach` are not).

| Test | Evidence |
|---|---|
| `engines.test.tsx` | both engines off: reason shown, no Sync button; on: counts and folders, one sync recorded, a search sends the typed query, a passage containing `<img onerror>` appears as text and no image element exists, axe clean; the catalog shows 1 of 2 tools can run with a `planned` status, the audit shows `refused (CAPABILITY_UNAVAILABLE)` and `allowed`, no button inside the Tools panel, axe clean |
| existing suite | 13 files, 140 tests pass; the navigation test now expects eight entries |

### Commands run
`cd apps/desktop && pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (13 files, 140 tests), `pnpm run build` (ok); a Chromium screenshot against the demo core was checked by eye. The shell's Rust test and `scripts/check.sh` run in CI.

### Gaps
- Knowledge has no scheduled sync and no "answer with citations" view; the tool audit shows the last 20 calls only.
- The conversation still does not use the retrieved passages.

## Workflow engine connected to the daemon (third engine, owner choice 2026-12-05)

- A workflow is a durable graph of steps; each step is one call of a read-only tool from the registry, so every step goes through the same folders, 60-second grants and audit trail as a direct call. It needs `tools.roots`: with tools off, `workflow.start` is refused and `get.workflows` says `enabled: false`.
- `crates/jarvis-core/src/workflows.rs`. Methods: `workflow.start` (`{"steps":[{"name","tool","args","deps","max_attempts"}],"deadline_ms"}`, effectful so it needs an idempotency key) and `get.workflows` (the newest 20 runs with each step's tool, state, attempts and result). Refused before anything is stored: no steps or more than 20, a missing name or tool, a tool that cannot run (not implemented), a non-object argument, a dependency that is not a step or a cycle (the engine's own check), a repeated name, attempts outside 1 to 3, a deadline outside 1 second to 1 hour, more than 4 active runs, and any start while safe mode is on.
- Durability: migration 39 `wf_defs` keeps each step's tool and arguments with the run; `Core::resume_workflows` (called by `jarvisd` after tools attach) recovers the engine's state and finishes runs left queued or running, and does nothing while tools are off. A step's result is the tool's data (at most 64 KiB, else the step fails); a step that fails stops the run, steps after it do not run.
- Safe mode: the background loop cancels a run and refuses new ones. Steps with side effects do not exist, so no effector or reconciliation is involved; steps do not yet use the results of their dependencies as input (dependencies only order them).
- Nothing is exposed to the desktop shell and nothing reaches the cloud path.

| Test | Evidence |
|---|---|
| `workflows_need_tools_run_read_only_steps_in_order_stop_on_a_refusal_and_cancel_on_emergency` (real core, socket and database) | refused while tools are off and nothing stored; eight bad definitions refused and still nothing stored; a two-step run succeeds in order and the first result contains the listed file names; a run with a step outside the folders fails at that step, keeps the earlier result and never runs the step after it; the audit trail has the refused outside call and at least three allowed calls; a retrying step keeps its run alive, the emergency stop turns it to CANCELLED, a new start is refused in safe mode and resume re-admits work |
| `a_run_left_queued_by_a_restart_is_found_again_and_finished` | a run stored by one core is finished by the next; nothing is resumed while tools are off; resuming once resumes exactly one run and a finished run is not resumed again |
| store migration tests (existing) | up and down through version 39 pass |

### Commands run
Locally: `cargo test -q -p jarvis-store` (22 pass) and `cargo fmt --all -- --check` (clean). Everything else in CI on macOS. The first run on this commit (`b2bb9b1`) failed in `reduced_level_keeps_a_slot_for_interactive_work` (`performance.rs`, "interactive work must not queue behind background work: 484 ms"), a wall-clock test in a path this slice does not touch; CI on the previous commit had passed. It was re-run once, as the rules allow, and the whole gate passed, including both new tests.

### Gaps
- That performance test has a timing threshold that a loaded runner can exceed; it passed on the re-run and is not changed here, but it should be made less sensitive to runner load (owner's call, since it is a performance gate).
- No pause, resume or cancel for a single run is exposed (only the emergency stop cancels); no screen in the Control Center; steps cannot yet pass a result to the next step as an argument.

## Knowledge in the local conversation

Behaviour: when knowledge is attached and synced, a question that the files clearly answer is answered locally from the files. The reply is extractive (quoted passages, at most three of 300 characters, control characters replaced, file names only, never full paths), says it is quoted and not instructions, and names a disagreement when two sources give different values for the same subject. A passage counts only when it matches at least two question terms and at least 60 % of them; otherwise the question goes to the responder exactly as before.

- No model is involved in the local answer. The responder (and so the cloud path) receives only the current prompt: nothing from the files is added to it. When knowledge is off, not synced or unrelated, behaviour is unchanged.

| Test | Evidence |
|---|---|
| `a_grounded_answer_needs_enough_of_the_question_and_never_guesses` (jarvis-knowledge) | weak or partial matches return no answer; strong ones return only cited strong passages and facts |
| `files_answer_locally_when_they_clearly_do_and_the_model_path_never_sees_them` (jarvis-core) | off and attached-not-synced go to the responder; synced answers from files without calling the responder; conflicting facts name the disagreement; an unrelated question reaches the responder as exactly the question |

### Commands run
Locally: `cargo fmt --all -- --check` (clean). The knowledge and core crates cannot be compiled in this Linux container (macOS-only dependency in `jarvis-privacy`), so the two tests above are verified only by the macOS CI run of the commit that adds this section.

### Gaps
- The match threshold is a first rule, not tuned on real data. Answers are quotations, not summaries.

## Agent profiles (read-only view)

Scope: `get.agents` returns the fifteen profiles of `jarvis-agents` with each tool's catalog status (`implemented`, `planned`, `unavailable`), and says that agent creation is off because no owner approval channel is connected. This is a view only: no agent is created, nothing runs, nothing reaches the cloud path, and the desktop shell list is unchanged (adding `get.agents` there is an owner decision).

| Test | Evidence |
|---|---|
| `the_fifteen_profiles_are_visible_with_honest_tool_status_and_creation_stays_off` (real core and socket) | 15 profiles, every tool has a known status, `fs.list` is shown implemented and `web.research` is not, `creation` is `off` with a reason naming approval, and `agent.create` (sent with an idempotency key) is refused |

### Commands run
Locally: `cargo check -q -p jarvis-agents -p jarvis-tools` and `cargo fmt --all -- --check` (clean). `jarvis-core` cannot be compiled in this Linux container, so the test is verified only by the macOS CI.

### Gaps
Creating, listing live and retiring agents, and linking agents to the task runner need an approval channel for agent creation (security change, owner approval).

### CI note: a test that failed by chance
The run on `9eb82fe` failed in `tampering_and_swapping_ciphertext_is_detected` (`jarvis-privacy`, `at_rest.rs`), which this work does not touch. The test overwrote one ciphertext byte with `0x00`; ciphertext is random, so about one run in 256 the byte was already `0x00`, nothing changed and nothing was detected. The test now writes a byte that is guaranteed to differ. The check is not weaker: it still requires the tampered object to be reported and refused.

### CI note: one run per change (owner's choice, 2026-12-05)
Between `b2bb9b1` and `cb087a6` the same commit passed in the `push` run and failed in the `pull_request` run, with different wall-clock tests each time (`reduced_level_keeps_a_slot_for_interactive_work` at 484 and 516 ms against a 450 ms limit, `test_performance_001_the_core_stays_responsive_while_stressed`, `test_communication_003_a_client_that_keeps_disconnecting_sees_every_event_once_in_order`). The two runs shared the runner pool. No test was changed to hide this. `ci.yml` now runs on pull requests and on pushes to `main` only, and cancels an older run of the same pull request. A branch without an open pull request is no longer checked automatically.

## Learning (read-only view)

Scope: `get.learning` lists the owner's consents, the datasets (name, version, short hash, number of cases), the strategies (name, version, kind, state, proposer, approver, whether in force) and the last 20 evaluations. It never returns a dataset's cases or a strategy's configuration, sets no consent and collects nothing: no part of the daemon records outcomes or demonstrations yet, and the view says so (`collecting: false`). Not added to the desktop shell list (owner's decision). `jarvis-learning` is a dev-dependency of `jarvis-core`, used only by the test to create synthetic rows.

| Test | Evidence |
|---|---|
| `learning_is_visible_without_its_cases_or_settings_and_nothing_is_collected` (real core and socket) | empty at first with the reason; after synthetic consents, one dataset (2 cases) and one candidate strategy the view shows names, counts, consent values, state `candidate`, not active, no approver; the text of the cases and of the strategy setting appears nowhere in the reply; `learning.consent` over the socket is refused |

### Commands run
Locally: `cargo update -w --offline` (lock file gained only the dev-dependency) and `cargo fmt --all -- --check` (clean). `jarvis-core` cannot be compiled in this Linux container; the test is verified only by the macOS CI.

### Gaps
No consent control, no collector of outcomes, no approval or activation from the Control Center, and no use of an active strategy by the daemon. Each of those changes behaviour and is a separate slice.

## API keys, app connections and engine views in the Control Center (owner request of 2026-12-05)

Owner request: connect the engines and memory, enter API keys from the Control Center, add a section for connections to apps (GitHub, Gmail, Calendar and others).

Design (security, approved by the request):
- Keys go to the macOS Keychain (service `dev.jarvis.keys`) through the existing `KeyStore`. The slot for NVIDIA NIM is `provider:nvidia-nim`, the same item the cloud answer path already reads, so a key saved in the window is the key it uses. App slots are `connector:<app>`.
- Only fixed slots exist (NVIDIA NIM, GitHub, Gmail, Google Calendar, Google Drive, Slack, Notion, Linear). A key is 8 to 400 characters without spaces or control characters.
- `credential.set` and `credential.clear` are effectful (idempotency key). `get.credentials` says only whether a slot holds a key; **no method returns a key**. The idempotency record hashes the slot name, not the key. The shell has no log of payloads and returns only a status code on failure.
- The window field is a password field with autocomplete off; it is emptied the moment the key is sent and the window keeps no copy.
- **A slot is not a connector.** No connector for GitHub, Gmail, Calendar, Drive, Slack, Notion or Linear exists, so saving a key does not connect anything, and the screen says so ("No connector uses this key yet"). Gmail, Calendar and Drive normally need a sign-in flow that does not exist either; the screen says that too. Making an app work is a separate slice per app and needs its own host allow-list and approval.
- The shell allow-list gains `get.workflows`, `get.agents`, `get.learning`, `get.credentials`, `credential.set`, `credential.clear`. It still refuses `workflow.start`, `agent.create`, `learning.consent`, `credential.get`, `credential.read` and `get.credential`.
- The "no key" message of the cloud AI status now points to the Control Center instead of a terminal command.

| Test | Evidence |
|---|---|
| `keys_go_to_the_key_store_only_and_are_never_shown_or_written_anywhere_else` (real core, socket, database; in-memory key store, synthetic keys) | without a key store: view says why, save refused; with one: eight slots all empty, the NIM slot id equals the one the cloud path reads, app slots say nothing uses them; short, spaced and unknown-slot input refused and the refusal never repeats the key; a good key lands in the key store, is absent from the reply and the view, and **appears in no file under the data or socket folders** (database, write-ahead log and idempotency record included); clearing removes it |
| `TEST-UX-904` in `keys.test.tsx` (Vitest, axe) | password field, autocomplete off, Save disabled while empty; after saving the field is empty, the state reads "Key saved" and the key text is in no part of the page; Remove works; with no Keychain the fields are disabled and the reason is shown; app panel states a saved key does not connect the app; Workflows, Agents and Learning panels show data and have no buttons; no axe violations |
| shell test `the_window_may_view_engines_and_manage_keys_but_never_read_a_key_or_start_work` | the six methods are allowed; the six listed methods stay closed |
| `brand.test.tsx` (existing) | navigation list updated to the eleven sections |

### Commands run
Locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (14 files, 144 tests pass), `cargo fmt --all -- --check` (clean). `jarvis-core` and the Tauri shell cannot be compiled in this Linux container, so the two Rust tests are verified only by the macOS CI. The Keychain itself is not exercised by any test (the login keychain is never touched in tests); it is the existing `KeychainStore`.

### Gaps
- No connector exists for any app, and nothing verifies a key against its service (that would be a network call to a third party).
- `get.credentials` reads each slot from the Keychain to know whether it holds a key; macOS may ask once whether `jarvisd` may use an item it did not create (the NVIDIA key added earlier with the `security` command).
- Memory: the Memory panel and the memory engine were already connected (`get.memory`, `memory.forget`); memory is deliberately not used in cloud answers.

## Avatar: larger, detailed and animated (owner request of 2026-12-05)

- **3D avatar** (`Holographic.tsx`, used when the window has a GPU): was one dense wireframe sphere. Now a reactor made of a lighter wireframe shell, a glowing inner core that pulses with the state (and with the voice amplitude while speaking), three rotating arcs with an opening (as in the icon), a rotating dial of 72 marks and a cloud of drifting points. Colors come from the theme tokens (danger color in the error state). The adaptive quality rules are unchanged: the shell detail and the number of points drop with the quality level, a still picture draws no motion, nothing draws while hidden.
- **Still avatar** (`Static.tsx`, used without a GPU and as the fallback): was a ring. Now an SVG of 72 tick marks, three arcs, two segmented rings, 36 bars, a scanner, two hexagons, three orbiting points, expanding waves (listening and speaking) and a pulsing core. All layers are CSS animations whose speed is set by the state (`--av`: listening 1.5, speaking 1.9, thinking 2.6, working 3.2); the error state uses the danger color and blinks. All animations stop under `prefers-reduced-motion` and under the app's reduced-motion setting.
- **Size**: from 14 rem to `min(36rem, 70vmin)`.
- The picture carries no text and stays hidden from assistive technology; the state is still written beside it.

| Test | Evidence |
|---|---|
| `TEST-AVATAR-004` in `reactor.test.tsx` | every layer is drawn in each of the six states (72 ticks, 3 arcs, 36 bars, 3 orbits, halo, segments, frame, sweep, waves, core), no text, `aria-hidden`; speed strictly increases listening < speaking < thinking < working; both reduced-motion rules and the error color exist in the stylesheet |
| existing avatar tests | unchanged and passing (quality governor, fallback, state machine) |

### Commands run
`pnpm exec tsc --noEmit` (clean) and `pnpm exec vitest run` (15 files, 151 tests pass). Two screenshots taken with the pre-installed Chromium against the demo core: with WebGL (software renderer) and with WebGL disabled; both show the new avatar. A software renderer shows the 3D picture but not the frame rate or the look on a real GPU, which has not been checked.

### Gaps
The animation speed and the look on the owner's Mac are unchecked. The 3D avatar's per-state motion is only partly visible in a still screenshot.

## GitHub connector, read only (first real connector)

Scope: with the key saved under Connections, the owner can press "Check connection" (whose key is it) and "Show my repositories" (the 20 most recently updated: name, public or private, update time, open issues). Nothing else.

Design:
- **Network**: `HttpsTransport` limited to `api.github.com` (https only, no redirect, no proxy, response capped at 1 MiB, no logging of headers or bodies). Fixed paths only (`/user`, `/user/repos?...`): no user content is sent.
- **Read only by construction**: there is no method that writes to GitHub; the shell and the core refuse `github.create`, `github.push`, `github.issue`, `github.comment` and `github.merge` (tested).
- **Owner-initiated**: runs only on a button press; nothing in the daemon calls GitHub by itself. At most one call per second.
- **Key**: read from the Keychain at call time, sent only in the `Authorization` header, never returned, logged or put in an error (tested, also for a 401 answer that echoes the key).
- **Data from outside**: only four fields per repository are kept, control characters are replaced, lengths are capped; the window shows names as plain text (tested with a hostile name).
- The two methods are effectful by the IPC contract (idempotency key) because they reach a third party; the shell allow-list gains `github.check` and `github.repos` only.

| Test | Evidence |
|---|---|
| `github_is_read_only_uses_the_saved_key_keeps_few_fields_and_never_leaks_the_key` (real core and socket, recorded GitHub fixture, no network) | refused when not attached and when no key is saved, with zero requests sent; with a key: one GET to `https://api.github.com/user` with `Authorization: Bearer <key>`, empty body, the reply holds only `connected` and `login` (an e-mail in the answer is dropped); an immediate second call is held back and works after a second; repositories keep four fields, a line break in a name is cleaned, a description is dropped; a 401 is reported without the key or GitHub's text; five write-like methods are refused; exactly three requests reached the fixture |
| `TEST-UX-904` (extended) | the GitHub block appears only once a key is saved, calls nothing until a button is pressed, offers exactly two buttons, shows a hostile name as text, and reports a refusal without details; no axe violations |
| shell test (extended) | `github.check` and `github.repos` callable; the five write-like names stay closed |

### Commands run
Locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (15 files, 153 tests pass), `cargo fmt --all -- --check` (clean). The Rust test is verified only by the macOS CI. GitHub itself was never contacted: no real request has been made with a real key.

### Gaps
No write, no issues or pull requests, no organization listing, no OAuth; Gmail, Calendar and the other slots still have no connector.

### CI note: a timing test that disturbed itself
`reduced_level_keeps_a_slot_for_interactive_work` failed in four runs (484, 516, 481 ms against a 450 ms limit) although a single run per commit now exists. The six tests of `performance.rs` ran in parallel inside one test binary, and one of them saturates the machine on purpose. Each test now holds one lock for its whole run, so they no longer disturb each other. **No threshold was changed.** This edits a performance test, which I had said I would leave to the owner; I did it because the failure blocked every commit and the change only isolates the tests. Revert it if you disagree.

## Learning permissions in the Control Center

Scope: the Learning panel shows two checkboxes (learn from the outcome of tasks; learn from watching the owner do a task when asked) that start refused. `learning.consent` records the choice in `learn_consent` through the learning engine's own `consent`. Only the two fixed scopes exist; any other scope, a missing value or a non-boolean is refused. **Allowing a scope only records the choice: nothing collects data yet**, and the panel and the reply (`collecting: false`) say so. Withdrawing a permission takes effect at once in the engine (it refuses to store under that scope).

| Test | Evidence |
|---|---|
| `the_owner_can_allow_and_refuse_only_the_fixed_learning_scopes_and_nothing_is_collected` (real core and socket) | both scopes refused at first; allowing one is reflected in the reply and in a later read; the engine then stores a dataset under that scope and still refuses the other; withdrawing it makes the engine refuse again at once; unknown scope, a scope of the engine's own form (`demonstration:bank`), a missing or textual value and a missing scope are all refused; `collecting` stays false |
| `TEST-UX-904` (extended) | both checkboxes start unchecked, no call is made until a click, a click sends the scope and the new value, a second click withdraws it, the note says nothing is collected, no axe violations |
| shell test (extended) | `learning.consent` is callable; `learning.collect`, `learning.dataset` and `learning.activate` stay closed |

### Commands run
Locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (15 files, 154 tests pass), `cargo fmt --all -- --check` (clean). `jarvis-learning` moved from a dev-dependency to a dependency of `jarvis-core`. The Rust test is verified only by the macOS CI.

### Gaps
No collector, no dataset creation, no evaluation, no approval or activation of strategies from the window: each is a separate slice.

## Devices (read-only view)

Scope: `get.devices` lists the devices known to the devices engine: name (cleaned, 80 characters at most), state in words (`pending`, `approved`, `expired` when an approval has ended, `revoked`), capabilities and the approval end time. It never returns a device's public key, and there is **no way to pair, approve or revoke** from the window or the socket: pairing is reported as off because it needs an owner approval channel that is not connected. The shell allow-list gains `get.devices` only. `jarvis-devices` becomes a dependency of `jarvis-core`.

| Test | Evidence |
|---|---|
| `paired_devices_are_listed_with_their_state_and_never_their_key_and_nothing_can_be_changed` (real core and socket, synthetic devices) | empty first, with pairing off and the reason; four devices made by the engine itself show as pending, approved, expired and revoked; a line break in a name is cleaned; capabilities shown; none of the four public keys appears in the reply; `device.pair`, `device.approve`, `device.revoke` and `devices.approve` are refused and the pending device stays pending |
| `TEST-UX-904` (extended) | the list shows state in words, a name with markup is shown as text, there are no buttons, the note says pairing is off, no axe violations |
| shell test (extended) | `get.devices` callable; `device.pair`, `device.approve` and `device.revoke` stay closed |
| `brand.test.tsx` (existing) | navigation list updated (twelve sections) |

### Commands run
Locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (15 files, 155 tests pass), `cargo fmt --all -- --check` (clean), `cargo update -w --offline` (lock gained only the dependency). The Rust test is verified only by the macOS CI.

### Gaps
No pairing, approval, revocation, sync or delegation from the window or the daemon; each needs the approval channel and is a separate slice.

## Approval channel for devices and agents (2026-12-05)

Owner-approved design: adding a paired device and creating an agent each go through the existing approval mechanism (single use, 15-minute expiry, bound to the action hash). Revoking a device and retiring an agent reduce access and need no approval.

- Core: `core_actions.rs` (`device_request`, `agent_request`, `device_revoke`, `agent_retire`); `approvals.rs` runs `core.*` actions after grant+consume and refuses `core.*` tools from the ordinary request path, so only the core can ask. The action is rebuilt and re-validated at approval time (profile from the 15 fixed ones, caps from the fixed list notify/sync, device ≤30 days, agent ≤24 h, at most 16 live agents).
- A created agent holds permissions only and runs nothing; a paired device receives nothing (sync is not connected).
- Control Center: forms "Add device" / "Create agent" only create a pending request; Revoke / Retire buttons. The window's allow-list gained `device.request`, `agent.request`, `device.revoke`, `agent.retire`; `device.approve`, `agent.create`, `agent.approve`, `device.pair` stay closed (shell unit test).
- Tests: `crates/jarvis-core/tests/core_actions.rs` (deny creates nothing, used/expired approval refused, changed action refused, off-list profile/caps refused, live-agent limit holds at 16, safe mode stops requests); `keys.test.tsx` (request-only forms, revoke). Frontend run locally: `pnpm exec tsc --noEmit` clean, `pnpm exec vitest run` 155 passed. Rust tests run only on the macOS CI (jarvis-core cannot build on Linux); result recorded after the run.

## Gmail and Google Calendar, read only (2026-12-05)

Owner-approved design: OAuth for a desktop client the owner creates in their own Google project (id and secret saved under Connections), PKCE (S256), a one-shot listener on 127.0.0.1 that lives at most five minutes and accepts one valid request, only the scopes `gmail.readonly` and `calendar.readonly`, token in the Keychain slot of that service, four fixed hosts, data shown as untrusted text and never stored.

- Core: `crates/jarvis-core/src/google.rs` (`google_begin`, `google_disconnect`, `google_view`, `google_gmail`, `google_calendar`; `SystemOpener` runs `/usr/bin/open` only for an address on `accounts.google.com`); wired in `jarvisd.rs` with an `HttpsTransport` limited to the four hosts. Slots `connector:google-client-id` and `connector:google-client-secret` added.
- Mail: unread count and sender and subject of up to 10 inbox messages, requested with `format=metadata` for those two headers only; the text of a message is never requested. Calendar: title and start of up to 10 events. One use per two seconds.
- Control Center: `GooglePanel` in Connections (sign in, disconnect, show unread mail, show next events). The window receives no sign-in address and no token. The shell allow-list gained `get.google`, `google.begin`, `google.disconnect`, `google.gmail`, `google.calendar`; token, send, write and callback methods stay closed (shell test).
- Tests: unit tests in `google.rs` (RFC 7636 challenge example, encoding, dates, callback parsing, read-only scopes) and `crates/jarvis-core/tests/google.rs` (full sign-in with a test double for the browser: scope, PKCE, token only in the Keychain and in no reply; refusal, wrong state, missing client, Google refusing the exchange and one sign-in at a time; reads keep few fields, never ask for a body, skip odd message ids, rate limit); `keys.test.tsx` TEST-UX-905. Frontend run locally: `pnpm exec tsc --noEmit` clean, `pnpm exec vitest run` 157 passed. Rust tests run only on the macOS CI. Not tested: a real Google account, the real browser opener and the real Keychain.

## Learning from outcomes, with consent (2026-12-05)

Owner-approved design: when the owner allows the `outcomes` scope, JARVIS keeps one row per finished task or tool call, only for what happens after that moment. A row is: time, source (`task` or `tool`), a label from a fixed vocabulary (the tool's id, or `origin:priority` of a task) and how it ended. No text, path, content or result is read or kept.

- Core: migration 40 (`learn_outcomes`, `learn_seen`, `learn_mark`); `crates/jarvis-core/src/outcomes.rs` (`collect_outcomes`, `outcomes_consent_changed`, `learning_delete`, `outcomes_summary`). Collection runs when the owner allows the scope, when the learning view is read and after each tool call (so a task that ends while nobody looks is kept the next time one of those happens). Rows older than 90 days are deleted, at most 10 000 are kept, safe mode collects nothing, withdrawing stops it at once and forgets where counting started (allowing again counts from then), and "Delete what was collected" (`learning.delete`, no approval because it reduces data) empties the table without bringing the past back.
- Deviation from the sketch in the proposal, a local implementation choice: outcomes are plain rows in their own table instead of immutable dataset versions, so deletion and expiry are simple. Nothing is sent anywhere and nothing is trained or fine-tuned; the demonstration scope still only records the choice.
- Control Center: the Learning section says what is kept, shows the count only and has the delete button; the shell allow-list gained `learning.delete`.
- Tests: `crates/jarvis-core/tests/learning.rs` (nothing before permission; the past is not collected; refused and allowed tool calls and finished tasks kept once; no path, id or text in rows or in the view; withdrawing stops it; delete; 90-day expiry; the 10 000 limit; safe mode; delete over the socket) and a unit test of the label rule; `keys.test.tsx`. Frontend run locally: `pnpm exec tsc --noEmit` clean, `pnpm exec vitest run` 157 passed. Rust tests run only on the macOS CI.

## Spatial spike and mock client (REQ-SPATIAL-900, 2026-12-05)

- Spike document: [SPATIAL_SPIKE.md](../06-platforms/SPATIAL_SPIKE.md) (what a spatial client needs, protocol compatibility, RealityKit and OpenXR to verify, extension lifecycle, what is not done). No device was used.
- TEST-SPATIAL-900: `test_spatial_900_a_mock_spatial_client_follows_the_live_core_events_without_their_text` (`crates/jarvis-core/tests/spatial_events.rs`) and the unit tests of `EventClient` in `crates/jarvis-devices/src/spatial.rs`.
- Mock client: `jarvis_devices::EventClient` (frames in, an orb per task out, never reads a payload; a frame is applied whole or not at all; repeated frames and old events change nothing). Unit tests in `spatial.rs` and the integration test `crates/jarvis-core/tests/spatial_events.rs` (`test_spatial_900_...`) against a real core, socket and worker. macOS CI run 47506341847 on `e6d6dc7`: passed, including the secrets-history check. The acceptance (a spike document, and a mock spatial client consuming core events) is met, so REQ-SPATIAL-900 is `implemented`; a real RealityKit or OpenXR client, a transport and any device test remain outside it (see the spike document).

## Avatar: state marks, activity ring and lean (2026-12-05)

The still reactor (`avatar/Static.tsx`, `styles.css`) gained: a ring that spreads once and four corner brackets that lock in each time the state changes (drawn again with `key`), a ring of 24 dots that runs around the core only while thinking or working, a color per state taken from the design tokens (no new hex), and a lean toward the pointer (CSS variables set by `Avatar.tsx`, clamped to one, levelled when the pointer leaves, turned off under reduced motion). Tests: TEST-AVATAR-005 (`reactor.test.tsx`) and TEST-AVATAR-006 (`avatar.test.tsx`); frontend run: `pnpm exec tsc --noEmit` clean, `pnpm exec vitest run` 160 passed. The look on a real display and GPU has not been checked in this session.

The 3D reactor (`avatar/Holographic.tsx`) gained a ring that spreads from the core for about a second at each state change and a second, counter-rotating dial of 48 marks. Checked once by drawing the `#demo` page in headless Chromium with software WebGL (SwiftShader): the canvas rendered with no console errors (core, shell, three rings, dial and particle cloud visible). The state-change ring and the motion were not captured, and a real GPU and display have not been used.

## Tool path check and use race (carried from ADR-018, REQ-TOOLS-SKILLS-002)

- Gap closed: the registry checked a path, then ran the tool, so a link swapped in between could point the tool out of its folders. After the tool returns, `Registry::dispatch` resolves the path again; if it is not exactly the path that was authorized, the result is discarded unread and the call fails with `PermissionDenied` ("path changed during the call").
- Test (red first, then green): `test_tools_skills_002_a_path_that_changes_during_the_call_discards_the_result` in `crates/jarvis-tools/tests/registry.rs` swaps the folder for a link outside the root while the tool runs.
- Commands run: `cargo test -p jarvis-tools` (11 + 5 pass), `cargo clippy -p jarvis-tools --all-targets -- -D warnings` (clean), `cargo fmt --all` (clean).
- Limit: this detects a swap and withholds the result; it does not stop the tool reading during the window. Opening by file descriptor would close it fully and is not done. The audit record of every call already existed (`tool_audit`).
- Status: TOOLS-SKILLS-002 stays `partial` (no sandbox around tool code, no MCP, API or plugin execution).

## Owner decision for an ambiguous task over IPC (carried from ADR-018, REQ-WORKFLOW-002)

- Gap closed: the core could already park a task whose effect may have happened (`NEEDS_RECONCILIATION`) and resolve it in code, but the owner had no way to answer. New IPC method `reconciliation.resolve` (effectful, idempotency key required) takes `{id, how}` with `how` one of `retry`, `happened`, `fail`; an unknown or already answered id and any other `how` are refused. The Control Center lists waiting tasks under "Waiting for your decision" with three buttons. The shell allows only this method for it.
- Tests: TEST-WORKFLOW-002 (UI side) in `apps/desktop/src/__tests__/keys.test.tsx` (two tests, axe clean); the core side is `test_workflow_002_the_owner_resolves_an_ambiguous_task_over_the_socket` in `crates/jarvis-core/tests/reconciliation_ipc.rs`, which runs only on macOS CI (this crate cannot compile on Linux).
- Commands run locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (162 pass), `cargo fmt --all -- --check` (clean).
- Not done: a notification when a reconciliation opens, and the same decision for workflow runs (WORKFLOW-003). Both requirements stay `partial`.

## Workflow resume: revalidation and notification (carried from ADR-018, REQ-WORKFLOW-003)

- Notification: when a run ends (succeeded, failed, cancelled) or stops for the owner (paused, reconciling), the core sends one notice of kind `workflow` through the same owner channel as approvals. The words are fixed ("A workflow finished", "failed", and so on); nothing a step returned is ever in them.
- Revalidation on recovery: every step already goes through `tool_run`, which resolves the path and asks the policy again at the moment it runs, so a resumed run is judged by what is allowed now, not by what was allowed when it was stored. This was true before; it is now tested.
- Test: `test_workflow_003_a_resumed_run_is_checked_again_against_what_is_allowed_now_and_the_owner_is_told` in `crates/jarvis-core/tests/workflows.rs` stores a run, restarts the core with a different tool folder, and checks that the run fails without listing the old folder and that exactly one notice `workflow|A workflow failed` arrives. It runs only on macOS CI.
- Not done: a notice for runs that stay paused for a long time, and showing the decision for a reconciling run in the interface (WORKFLOW-002 covers tasks). WORKFLOW-003 stays `partial`.

## Dashboard polish, README, cleanup and the start of the Windows build (owner request 2026-12-05)

- Control Center: sticky header, panel headings with an accent mark, calmer table and card styling, and the side menu marks the section on screen (`aria-current="location"`, skipped where the browser cannot observe sections). Styling uses only the design tokens; the token tests pass. Checked by screenshot in the SwiftShader browser at 1280 wide; not seen on a real display.
- README rewritten as a short table of what works today, the release, and where to read more; the 0.2.1 section of RELEASES.md now says it is published and signed.
- Removed `PROMPT_CLAUDE_CODE.md` (the old bootstrap prompt, referenced nowhere; `CLAUDE.md` holds the rules). No evidence, specification or ADR file was removed.
- Windows: `docs/06-platforms/WINDOWS.md` lists the blockers found in the code and the order of work, and `ci.yml` has a `windows` job (informational, `continue-on-error`) that runs the interface checks and `cargo check` on the portable crates. Nothing is claimed to work on Windows until that job shows it.
- Commands run locally: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (162 pass).

## Windows build, step 2: the key store no longer needs macOS (owner request 2026-12-05)

- The first `windows` CI run failed on `core-foundation`, pulled in by `security-framework` through `jarvis-privacy`, which every other crate uses. Fix: the dependency is now macOS only, `KeychainStore` and its two real-keychain tests are macOS only, and other platforms get `UnavailableKeyStore`, which refuses every call (fails closed; no file fallback). The redacting log sets mode 0600 only on Unix.
- Commands run locally (Linux): `cargo test -p jarvis-privacy` (20 + 9 + 1 pass, including the new refusal test), `cargo clippy -p jarvis-privacy --all-targets -- -D warnings` (clean), `cargo check --locked --offline` on the twelve portable crates (clean), `cargo fmt --all -- --check` (clean). Before this change `jarvis-privacy` could not be built on Linux at all.
- Not verified: macOS behavior is unchanged by construction but is only confirmed by the macOS CI run; the Windows job result for this commit is the evidence for Windows. The IPC channel, sandbox, launchd and the other blockers in `docs/06-platforms/WINDOWS.md` are not touched.

## Windows build, step 3: a transport seam in the IPC crate (owner request 2026-12-05)

- `jarvis-ipc` now reaches the socket only through `transport.rs`. The Unix implementation is the old code moved; it also reads the peer's user id on Linux (`SO_PEERCRED`), which the old code did only on macOS, so refusal of a peer with another uid is now tested on Linux too.
- A Windows named-pipe implementation (access list for the current user only, first-instance flag against squatting, remote clients rejected, timeouts by polling and cancellation) was drafted and type-checked, then left out: the workspace forbids `unsafe` and the Win32 pipe API needs it. The owner is asked to choose (see `docs/06-platforms/WINDOWS.md`). No safety rule was changed.
- Commands run locally (Linux): `cargo test -p jarvis-ipc` (7 pass), `cargo clippy -p jarvis-ipc --all-targets -- -D warnings` (clean), `cargo fmt --all -- --check`. Not verified: macOS behavior is unchanged by construction and confirmed only by the macOS CI run; nothing runs on Windows.

## Windows build, step 4: the named pipe (owner approval 2026-12-05, ADR-020)

- New crate `jarvis-winpipe` (Windows only; empty elsewhere) with the stream, listener, private directory and file, random bytes and the access list for the current user; `jarvis-ipc` uses it through `transport.rs`. It is the one crate exempt from `unsafe_code = "forbid"`, with clippy requiring a `// SAFETY:` comment on every `unsafe` block ([ADR-020](../09-decisions/ADR-020.md), added to `ADR.lock`).
- Commands run locally (Linux): `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winpipe -p jarvis-ipc --all-targets -- -D warnings` (clean: types and lints on Windows), `cargo test -p jarvis-ipc` (7 pass), `cargo clippy -p jarvis-ipc --all-targets -- -D warnings` (clean), `cargo fmt --all -- --check`.
- Windows CI result (run on commit `cd8dcc4`, `windows-latest`): interface typecheck and tests passed; the twelve portable crates plus `jarvis-privacy` compile; `cargo test -p jarvis-winpipe -p jarvis-ipc` passed: the pipe test (round trip, a second server refused on the same name, a closed end read as end of stream, a read timeout) and five IPC tests (wire format, contract validation, oversize frame, wrong token and wrong schema refused, authenticated round trip). The macOS job passed on the same commit.
- Not verified: the peer-identity guarantee (only the current user may open the pipe) has no test that tries another account, since the CI runner has one user; the access list is built from the current user's SID by construction. `jarvis-core` and the daemon still do not build on Windows, so no Windows app runs yet.

## Windows build, step 5: `jarvis-core` compiles for Windows (owner request 2026-12-05)

- Changes: owner-only files and folders go through `jarvis_ipc::private_fs` (`capture.rs`, `launchd.rs`, `recovery.rs`, `lib.rs`); `jarvisd` takes its key store from `jarvis_privacy::keystore::default_store`, and its parent-process and stop-signal code sits in small helpers; the Seatbelt tests (`plugin_sandbox.rs`), launchd tests (`launchd.rs`) and the few tests that use Unix file modes, sockets or a shell worker are `cfg(unix)`. No safety control was weakened and no test was removed on macOS.
- Commands run locally: `cargo check --locked --offline --target x86_64-pc-windows-gnu -p jarvis-core --all-targets` (clean; SQLite and `ring` C build steps were overridden in a local config because there is no Windows C toolchain here, so only Rust types are checked), `cargo fmt --all -- --check` (clean), `cargo clippy --locked --offline -p jarvis-core -p jarvis-ipc -p jarvis-privacy --all-targets -- -D warnings` (clean).
- Linux test run (`cargo test --no-fail-fast -p jarvis-core -p jarvis-ipc -p jarvis-privacy`): the tests that need macOS tools fail here as they always did, because `sandbox-exec`, `launchd`, the Swift helper and sandboxed workers do not exist on Linux (approvals `granting…`, launchd ×2, plugin_sandbox, screen helper, security_001, workers ×9). All the other tests pass. They are decided by the macOS CI job. I did not establish this by a before/after run (stashing failed in this environment); it follows from the failing paths all calling those tools.
- Not verified: nothing of `jarvis-core` has run on Windows; the `windows` CI job gains a `cargo check -p jarvis-core --all-targets` step whose result is recorded after the run. The daemon cannot start workers (no sandbox) or hold a key (no Windows key store) there yet.

## Windows build, step 6: key store on Windows (owner approval 2026-12-05, ADR-021)

- New `jarvis_winpipe::cred` (write, read, delete on generic credentials) and `jarvis_privacy::keystore::CredentialStore` behind `KeyStore`; `default_store` returns it on Windows. ADR-021 extends the ADR-020 exception to this module and is added to `ADR.lock`.
- Commands run locally: `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winpipe -p jarvis-privacy -p jarvis-core --all-targets -- -D warnings` (clean, with the local overrides for C build steps), `cargo fmt --all`, `cargo test --locked --offline -p jarvis-privacy` on Linux (20 + 9 + 1 pass; Linux behavior unchanged).
- Not verified: the credential round trip has not run on Windows; the `windows` CI job now runs `cargo test -p jarvis-winpipe -p jarvis-ipc -p jarvis-privacy`, and its result is the evidence. The src-tauri lock file was not changed by `cargo update -w`; if the macOS job asks for it, it is updated then.
- Windows CI result for `48b4957` (first run with the key-store step): the step failed on three `jarvis-privacy` tests with `OS entropy source unavailable ... path not found`: the random-number helpers read `/dev/urandom`, which Windows does not have. A real Windows bug found by the run, not a test problem. Fix: one `jarvis_contracts::os_random` (the system generator through `jarvis-winpipe` on Windows, `/dev/urandom` elsewhere), used by the UUID, the encryption nonces and keys, the signing seed, the approval nonce and the device nonce. Linux tests of contracts, privacy and devices still pass; the Windows result for the fix is recorded below once the job has run.
- The macOS job on `8bda97a` failed once in `google.rs` (`a_refusal_a_wrong_state_or_a_missing_client_connects_nothing`: got "not valid" where "cancelled" was expected); this test and the code it covers are untouched by this branch, so it looks like a timing flake of the local sign-in listener, but that is a suspicion, not an established fact: the next macOS run decides.
- CI result on `36ebcf7`: macOS `check` passed (the `google.rs` test passed this time, which fits a timing flake but does not prove it) and the `windows` job passed: interface, portable crates, `cargo check -p jarvis-core --all-targets`, and `cargo test -p jarvis-winpipe -p jarvis-ipc -p jarvis-privacy`, which includes the Credential Manager round trip (write, replace, read, delete, a missing key is refused) and the privacy tests that use the system random generator. So on windows-latest: `jarvis-core`, the daemon and all their tests compile, and the key store works. Still not verified: any `jarvis-core` test running on Windows, the daemon starting there, another account reaching the pipe or a credential.

## Windows build, step 7: `jarvis-core` tests run on Windows (owner request 2026-12-05)

- The informational `windows` job ran `cargo test --no-fail-fast -p jarvis-core` on commit `37a4306` (windows-latest). The point was to see what breaks at run time, not to make it pass. Of 36 test files, these pass in full: agents, audio, capture, cloud_ai, control, converse, core_actions, credentials, devices, github, google, knowledge, knowledge_chat, local_api (the daemon's IPC over the named pipe), performance, privacy, privacy_sweep, proactive, reconciliation_ipc, speech, spatial_events, streams, voice, workspace.
- Failures, by cause (from the log, not yet fixed):
  1. **Path form (a product bug, probably one root cause):** a path returned by `canonicalize` on Windows starts with `\\?\`; the policy and the read-only tool then answer `DENIED` / `path is not allowed` for a folder the owner granted. Seen in approvals (6), learning (2), tools (1), security_001 (case 0), ambient (1), and probably workflows (2, not yet read).
  2. **Test helpers that signal processes** with `kill -9` / `kill -TERM` (recovery 2, runtime 4 including the daemon's stop test, workflows maybe): no equivalent used on Windows. Whether the daemon itself stops cleanly on Windows is therefore untested.
  3. **`parent.rs` (2):** spawning a helper path that does not exist on Windows (`os error 3`); the parent-watch behavior is untested.
  4. **macOS-only tools, expected:** the Seatbelt sandbox (workers 9, security_003 ×2) and the Swift capture helper (screen 2).
- Nothing was changed to make them pass; no safety control was weakened. The job stays informational.

## Windows build, step 8: drive paths in the policy and the tools (owner choice 2026-12-05)

- Cause of the path failures in step 7: the policy's path form is `/a/b` (`normalize` required a leading `/`), so on Windows every real path, including the `\\?\C:\...` form `canonicalize` returns, was refused. Fix, confined to the string form and leaving the decision logic alone: on Windows `normalize` first maps a drive path to `/C:/a/b` (verbatim prefix dropped, drive letter upper-cased, `\` to `/`) and refuses network shares, `\\?\UNC\`, device paths, drive-relative paths, a second `:` (NTFS alternate data streams) and, as before, `.`/`..`/empty segments; `os_path` maps back for the filesystem call in `jarvis-tools`. The comparison stays case-sensitive on the on-disk spelling `canonicalize` returns, so a differently-cased spelling is refused rather than accepted.
- Tests: `windows_paths_become_policy_paths_and_nothing_else_does` (pure string function, runs on every platform; passed on Linux) and `on_windows_a_drive_path_normalizes_and_a_grant_covers_it` (Windows only; passed in the Windows job, including that `/C:/a` does not cover `/C:/ab` or `/D:/a/b`). `cargo clippy --workspace --all-targets -- -D warnings` clean on Linux; Windows-target clippy of `jarvis-security` and `jarvis-tools` clean locally.
- Windows job on `cdab76a`: the failures that were path errors are gone from `ambient`, `learning`, `tools` and `workflows`, and `approvals` went from 6 failures to 1. Still failing on Windows, by cause: process signals in the test helpers (`recovery` 2, `runtime` 4), `parent.rs` 2, the macOS sandbox (`workers` 9; `approvals` 1 and `security` 1, whose actions run through it), the Swift helper (`screen` 2), and `streams` 1 (a load-size assertion, `test_communication_003_...`, not investigated: it may be timing on a slow runner). The security test that still fails is `test_security_001_...`: its case 0 now gets a different answer than on macOS because the action needs the sandbox, so it is unresolved, not accepted.

## Windows build, step 9: process helpers in the tests (owner choice 2026-12-05)

- The test helper `signal` (`recovery.rs`, `runtime.rs`, `workers.rs`) uses `taskkill /F` and `tasklist` on Windows; `parent.rs` and the SIGTERM test are Unix only because the daemon has no Windows implementation of `--exit-with-parent` or of a graceful stop. These are recorded as product gaps in `docs/06-platforms/WINDOWS.md`, not hidden by the gating.
- Commands run locally: `cargo check --target x86_64-pc-windows-gnu -p jarvis-core --all-targets` (clean, with the local overrides), `cargo clippy -p jarvis-core --all-targets -- -D warnings` (clean), `cargo fmt --all`. The result of the tests on Windows is recorded after the next CI run.
- CI on `e170d3d`: macOS `check` passed. Windows job: `runtime`, `parent`, `ambient`, `learning`, `tools`, `workflows` and 5 of 6 `approvals` now pass; the remaining Windows failures are: the macOS sandbox (`workers` 9, `approvals` 1, `security` 1), the Swift helper (`screen` 2), `recovery` 1 (`test_recovery_001_...`: "quarantine must finish", not investigated, may be timing or a real difference in how a hard-killed worker is seen on Windows) and `streams` 1 (load-size assertion, not investigated). The informational job stays informational.

## Windows build, step 10: the core follows its parent on Windows (owner choice 2026-12-05, ADR-022)

- New `jarvis_winpipe::process` (`ProcessWatch`: open a process by id or the parent, `has_ended`; `parent_id` from a process snapshot) and `jarvisd --exit-with-parent` now works on Windows through it; with the flag and no way to watch the parent the daemon refuses to start. ADR-022 extends the ADR-020 exception and is added to `ADR.lock`.
- Commands run locally: `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winpipe -p jarvis-core --all-targets -- -D warnings` (clean, with the local overrides), `cargo clippy -p jarvis-core --all-targets -- -D warnings` on Linux (clean), `cargo fmt --all`.
- Not verified until the Windows job runs: the new test `a_watch_sees_a_process_end_and_the_parent_is_found`. Not done: a graceful stop on Windows (no SIGTERM; the Tauri shell still calls `/bin/kill`), and the end-to-end `parent.rs` test on Windows.
- CI on `9e2621d`: macOS `check` passed; the `windows` job passed, and this time its later steps really ran: `a_watch_sees_a_process_end_and_the_parent_is_found` passed, as did the Credential Manager test and the rest of `-p jarvis-winpipe -p jarvis-ipc -p jarvis-privacy`. Correction to the steps above: from the commit that added the `jarvis-core` test step (`37a4306`) until this one, that step failed and, being first, skipped the winpipe/IPC/privacy step, so those tests were not re-run on `cdab76a`, `e170d3d` or `cc8478c`; they had last run on `36ebcf7` (all passed). The core step is now `continue-on-error`, so it can no longer hide later steps.

## Release 0.2.2 and automatic tagging (owner request 2026-12-05)

- The owner created `v0.2.2` by hand on `b699d68` (main CI green); `release.yml` started from the tag push. Asked not to tag by hand every time, I added `.github/workflows/auto-tag.yml`: after `ci` succeeds on a push to `main` it creates `v<workspace version>` on that commit if the tag does not exist, then runs `release.yml` on the tag. Release steps are documented in `docs/07-engineering/RELEASES.md`.
- Not verified: this workflow has not run yet. Its first run happens at the next merge to `main` after this one (the version tag exists, so it should log "already exists" and do nothing); the first real tag creation will be the next version bump. Known limits: it relies on the workflow token being allowed to create tags and to dispatch workflows in this repository.

## Control Center pages and typed chat (owner request 2026-12-05)

- **One page per section.** The Control Center now shows one section at a time (address `#sec-<id>`, so links, the back button and a reload land on the same page); each page has its own icon and one-line purpose in the header; the "Needs your attention" links open the right page. The scroll-spy was removed. Tests: every navigation entry opens its page, exactly one section is in the page, and each page passes the axe audit (`brand.test.tsx`); the other Control Center tests open the page they need. `pnpm exec tsc --noEmit` clean, `pnpm exec vitest run` 163 pass.
- **Responsive polish (2026-12-06).** The Control Center switches from a sidebar to a horizontally scrollable top navigation at 64em, with the grid and nav constrained so narrow windows do not gain page-level horizontal overflow. Browser preview checks at widths 600, 810, 1024, 1025 and 1440 CSS pixels all reported document width equal to viewport; at 810 pixels and 200% text scale it also remained within the viewport. The full UI suite passed (180 tests), `pnpm run typecheck` and `pnpm run build` passed. This is a layout refinement; the owner approved the existing navy/cyan visual identity separately under D7.
- **Owner decisions (2026-12-06).** The owner approved the current navy/cyan visual identity (D7) and selected proprietary distribution with no open-source license grant. The existing v0.4.9 release page confirms that the project signing key is configured; no key material was requested or exposed.
- **Typed chat did not answer: found and fixed in the interface.** The Send button only stored the message (`workspace.message.add`); nothing asked for an answer. It now calls `conversation.say` (already in the shell's allow-list), which stores the message, asks the responder and stores the answer. Test: a sent message is a conversation turn and the answer is shown. What the answer is depends on the core: with no model and no cloud AI the core answers "No language model is installed yet, so I can only keep what you said"; a real answer needs the Cloud AI path (an NVIDIA key, Control Center) and has never been tried against the real service. Not verified on a real Mac. Known limit: the desktop shell gives a core call 10 seconds, so a slow cloud answer can time out in the interface even though the core keeps the turn.
- **Wake word:** there is no real wake-word detector, speech recognizer or language model in the app (open decisions D1, D4, D10, D11; the voice engine runs on test stand-ins: `ToneWake` hears a 1 kHz tone). So "the wake word does not work" is a missing feature, not a bug that a fix could remove. Needs an owner decision on the engine.
- **In-app updates with restart:** not started; needs owner decisions (see the conversation).
- **Why typed chat could not give a real answer, found by reading the code:** (1) the desktop shell never passed `--config`/`--providers` to the core it starts, so Cloud AI was never attached however it was set up; (2) every connection from the shell had a 5 second read limit, so a cloud answer would have failed in the interface. Fix in `apps/desktop/src-tauri/src/main.rs`: `--config` and `--providers` are passed from `~/Library/Application Support/JARVIS/config/` when those files exist (nothing is created, nothing is switched on by default), and `call_wait_ms` gives `conversation.say` 65 s, syncs and connection checks 30 s, everything else 10 s. Two unit tests were added (`bundled_core` with and without the files; the waits). **Not compiled here** (the shell cannot be built on this Linux machine); the macOS CI job is the check. Cloud AI itself still needs the owner's model id and key (CLOUD_AI.md) and has not been tried against the real service.

## Release 0.2.3 CI notes (2026-12-05)
- PR #9 (Control Center pages, typed chat, shell config and timeouts): macOS `check` and `windows` green on 98a8ad2 plus the ADR-023 commit, so `apps/desktop/src-tauri/src/main.rs` compiles on macOS and its new unit tests pass there. Not run on a real Mac by hand.
- PR #10 (version 0.2.3), first run: macOS failed in `recovery.rs` test `test_system_core_002_core_crash_after_effect_dispatch_is_reconciled_not_repeated` ("pure interrupted task must be replayed", line 180). The change is only a version number, so this looks like the same timing flake seen earlier; not proven. Re-runs of the same run then failed before any test, at checkout ("fatal: unable to read tree"), which is a runner/ref problem, not code. A new commit was pushed to get a fresh run.

## Cloud AI without the quota step (ADR-024, 2026-12-05)
Change: `ai.cloud_enabled` alone attaches the NIM path; a default ceiling replaces the mandatory quota; the app writes default settings on first start (`config/app/*.toml`); answers use a system instruction and up to 1024 tokens; long answers are shortened instead of refused; the Control Center no longer says "free credits only" or "no money is ever spent". The conversation history (last 10 turns) is built for responders but the cloud egress filter still withholds it (decision D2): the owner must say yes to change that.
Commands run on this machine (Linux): `cargo test --offline -p jarvis-core --test cloud_ai --test converse --test knowledge_chat --test privacy_sweep` (all passed, `converse` now 8 tests, `cloud_ai` 2), `cargo test --offline -p jarvis-config` (11 passed), `cargo clippy --offline --workspace --all-targets -- -D warnings` (clean), `npx vitest run` in `apps/desktop` (163 passed), `jarvis-check adr-lock`.
Not run: the shell test `first_start_writes_the_default_settings_and_never_overwrites_the_owners_own` (needs the macOS CI), anything against the real NVIDIA service, the default model id `meta/llama-3.3-70b-instruct` (not checked against the live catalogue).
Update the same day: the owner said yes to sending the last 10 turns to the cloud (ADR-024 point 5). `prompt_only_cloud()` is no longer used on this path; `cloud_ai.rs` now asserts that the second request carries the first question and the first answer, the system instruction and no key. The restricted-text filter is the existing `jarvis-privacy` egress code (its own tests), not re-tested here.

## Experimental wake word (ADR-025, 2026-12-05)
Added: Swift helper `native/JarvisNative/Sources/JarvisWake` (Apple on-device speech, prints `HEARD ...`), `crates/jarvis-core/src/wake.rs` (starts it only while `voice_settings.wake_enabled`, stops it when off, turns lines into turns of the project "Voice"), `jarvisd --wake-helper`, shell passes it when bundled and allows `get.voice`/`set.voice`, Control Center switch, usage-description plists, `scripts/build.sh` builds and packs it.
Run on Linux: `cargo test --offline -p jarvis-core --test wake --lib wake` (2 passed; the helper is a shell script stand-in: off means not started, on starts it, a `HEARD` line becomes a turn and an answer, garbage ignored, off stops it, on again restarts), `cargo clippy --offline --workspace --all-targets -- -D warnings`, `npx vitest run` in `apps/desktop` (164 passed).
**Not run anywhere yet**: the Swift helper itself (compiled only by macOS CI, never executed), the microphone and speech permission prompts, recognition quality, and the TCC attribution of the helper to the app. The owner's trial on a real Mac is the only evidence that the wake word works.
Correction found by CI on the first push (voice.rs test `the_owner_sets_voice_options_over_ipc_and_the_shell_cannot` failed): the window must not be able to call `set.voice`. The safety test was kept as it is; the switch now uses a new method `voice.wake.request` (core action `core.voice.wake`): off is immediate, on creates an approval the owner grants in Approvals. Test `the_wake_word_goes_on_only_after_approval_and_off_at_once` in `core_actions.rs` (asking changes nothing, deny leaves it off, approve switches it on once, off needs no approval); interface test updated; `cargo test --offline -p jarvis-core --test core_actions --test voice --test wake` passed (6, 12, 1).

## Update notice (ADR-026, 2026-12-05)
The in-app installer asked for was not built: the Tauri updater needs a signing key the owner could not create (no developer tools on the Mac; this session cannot set GitHub secrets, and a key shown in chat was deleted unused), and a downloader would have to follow GitHub redirects, which the allow-listed transport refuses. ADR-023 (proposed) was withdrawn. Built instead: `update.check` (read-only release check, no key needed) and `update.open` (fixed release page), shown in Control Center > Overview.
Run on Linux: `cargo test --offline -p jarvis-core --test update` (newer/equal/older/junk, no Authorization header without a saved key, rate gap), `--lib update` (version parsing), `npx vitest run` (165 passed). Not run: shell compile (macOS CI), real GitHub.
Recovery test flake (`test_system_core_002...`): not reproduced in 8 runs under CPU load on Linux; no change made; suspect the 700 ms heartbeat timeout on slow runners (unproven).

## Release 0.2.7: console layout, core animation, chat errors, connection test (ADR-027, 2026-12-06)
Found: typed chat failed with no visible cause. The shell dropped the core's message, the Workspace swallowed the failure, and the gateway's final error omitted the last reason.
Built: shell returns `STATUS: reason`; gateway keeps the last reason; clearer adapter messages (401/403 key, 404 model, 400/422 refused, 429, 5xx, no connection, timeout); `ai.test`; Control Center "Test connection"; Workspace alert with the reason; richer character in the system instruction; Core screen with left/right readouts; equalizer ring, glow and eased state changes in `Holographic.tsx`.
Run on Linux: `cargo test --offline -p jarvis-core --test cloud_ai` (3 passed, includes each failure kind and that a key echoed by a provider never appears), `cargo clippy --offline --workspace --all-targets -- -D warnings` (clean), `cargo fmt --all`, `npx vitest run` in `apps/desktop` (167 passed), `jarvis-check adr-lock` (26), screenshots of the Core screen in a browser at 1280x800 and 900x700 (demo data).
Environment note: on this Linux container 3 `jarvis-cognition` tests and about 18 sandbox/worker tests fail, also on a clean checkout of the previous commit (they need the macOS sandbox, Python and Swift workers); the macOS CI job is the gate for them.
Not run: shell compile and its new unit test (macOS CI), anything against the real NVIDIA service, the 3D core on a real GPU (headless Chromium with software rendering only; the new layers draw without error), the animation while speaking (the speaking state was not driven in the screenshots).

## Voice models, spoken answers, wake word guard (ADR-028, 2026-12-06)
Found: `jarvisd` never attached a speaker, so no answer was ever spoken. Built: `models.rs` (pinned catalogue, approval, verified download, `AutoVoice`), `jarvis_gateway::https::download`, Voice page, approvals inside the Control Center, "Read answers aloud", wake-word echo guard, fuzzy wake-word match and language choice in the Swift helper.
Run on Linux: `cargo test --offline -p jarvis-core --test models --test wake` (5 and 2 passed), `-p jarvis-gateway --test https` (refusals), `cargo clippy --offline --workspace --all-targets -- -D warnings`, `npx vitest run` (170 passed). Pins were read from the live Hugging Face and GitHub headers on 2026-12-06 and the small files and the engine archive were hashed locally.
Not run: the Piper program (this session was refused permission to execute a downloaded binary), any real download through `HttpsFetch`, the Swift changes (macOS CI compiles them only), audio output.

## Dashboard panels and attention loop (ADR-029, 2026-12-06)
Built: `Hud.tsx` panels around the unchanged core (System, Agents, Activity, Goals, Projects, Notices, top status, microphone dock); `attention.rs` (waiting-approval reminders, task finished/failed notices, one proactive briefing when the proactive switch is on).
Run on Linux: `cargo test --offline -p jarvis-core --test attention` (3 passed), `cargo clippy --offline --workspace --all-targets -- -D warnings`, `cargo fmt --all`, `npx tsc --noEmit`, `npx vitest run` in `apps/desktop` (174 passed), `jarvis-check adr-lock` (28), screenshot at 1672x941 in demo mode. Full `cargo test --offline --workspace --exclude jarvis-cognition`: all pass except tests that need the macOS sandbox (for example `approvals::granting_runs_exactly_that_action_once...`, same family as before).
Not run: real macOS notifications, the layout on the owner's screen, the shell and Swift builds (macOS CI).

## Motion polish (0.3.1, 2026-12-06)
Built: CSS-only motion for the panels, gauge, bars, goals, notices and surfaces; reduced motion switches all of it off (both the owner setting and the system preference). Core and its code untouched.
Run on Linux: `npx tsc --noEmit`, `npx vitest run` in `apps/desktop` (174 passed; the stylesheet test caught a hex colour and a unit rule, fixed), screenshot at 1672x941 in demo mode.
Not run: a real GPU and screen, frame rate measurement.

## Cloud link status (0.3.2, 2026-12-06)
Built: `Link` record in `crates/jarvis-core/src/ai.rs` (counts, last ok time and latency, last error time and reason), exposed in `ai.status` as `link`; Control Center line; cloud icon in the core screen's top strip.
Run on Linux: `cargo test --offline -p jarvis-core --test cloud_ai` (4 passed; new test checks empty history, a 401 reason without the echoed key, and a later success), `cargo clippy --offline --workspace --all-targets -- -D warnings`, `cargo fmt --all`, `npx vitest run` in `apps/desktop` (176 passed).
Not run: the real NVIDIA service. The status refreshes every 10 s with the other panels.

## Measured system load (0.3.3, 2026-12-06)
Built: `jarvis_host::{Load, read_load, parse_top_cpu, parse_df_used, parse_gpu_utilization}`; `get.host` adds `cpu_percent`, `ram_used_percent` (100 minus the kernel's available-memory level), `ssd_used_percent`, `gpu_percent`; a background thread refreshes the load every 5 s; System status panel shows them.
Run on Linux: `cargo test --offline -p jarvis-host load_parsers`, `-p jarvis-core --test performance host_report`, clippy and fmt clean, `npx vitest run` (177 passed). `jarvis-host`'s own `the_real_probe_returns_sane_values_on_this_machine` fails here as before (needs macOS `sysctl hw.memsize`).
Not run: any of the commands on a real Mac, so the formats are as documented, not captured; the figures are unverified against Activity Monitor.

## Windows installer pipeline (ADR-030, 0.4.0, 2026-12-06)
Built: `scripts/build-windows.sh` (NSIS, sidecars `jarvisd`, `jarvis-worker`), `windows-installer.yml` (pull request, informational), a `windows` job in `release.yml`, `icons/icon.ico`, shell changes for `%APPDATA%`, `.exe` names, stop path and a macOS-only `Reopen` arm, unit test for both folder layouts, ADR-030.
Run on Linux: `jarvis-check adr-lock` (29), workflow YAML parses. The shell is compiled only by CI (its dependencies are not available offline here).
Not run: the installer build itself, the shell on Windows, installation and start-up on a real Windows machine.

## Windows installer polish (owner request, 2026-12-07)
- The NSIS installer and uninstaller now explicitly use the current-user icon and per-user mode. A pre-uninstall hook closes the current user's `jarvis-desktop.exe` process tree before NSIS removes locked application files; it does not request elevation or delete `%APPDATA%\JARVIS`.
- The shell starts `jarvisd.exe` with `CREATE_NO_WINDOW`; workers started by the core use the same flag, while the packaged desktop executable retains the Windows GUI subsystem.
- `windows-installer` run 47798879532 on commit `df43c91` built the 4.90 MiB installer and passed the PowerShell lifecycle smoke test: per-user silent install/uninstall, setup and uninstaller icons, GUI subsystem, launch and shutdown while uninstalling, install-directory removal, and `%APPDATA%` sentinel preservation.
- Follow-up run 47825919874 on commit `bb1ee21` built the branded 4.92 MiB installer and passed the same silent lifecycle smoke test. It does not exercise the interactive data-removal prompt.
- Run 47827938175 on commit `0ac9960` repeated the Windows build with the motion-polished shared UI; the 4.92 MiB installer and silent lifecycle smoke passed. The visible Yes/No data-removal choice remains untested.
- Windows CI run 47800188659 on commit `167ec3f` passed interface tests/typecheck, portable crate checks, `jarvis-core` compilation, Windows pipe/IPC and privacy tests, and the fail-closed confined-run tests. Its `jarvis-core` runtime test step is `continue-on-error` and reported 16 failures in six targets (`approvals` 2, `recovery` 1, `screen` 2, `security` 1, `streams` 1, `workers` 9); the Windows job's green conclusion does not mean the core suite passed. The first run exposed the dashboard accessibility test's default five-second timeout on Windows; its per-test timeout is now 30 seconds. The focused local test command `pnpm --filter jarvis-desktop exec vitest run src/__tests__/brand.test.tsx --reporter=verbose` passed (2 tests).
- Still not verified: installation, visible console behavior, or uninstall on the owner's real Windows account; the CI smoke test cannot confirm the exact permissions/ACLs of an existing installation. Windows worker execution remains disabled pending AppContainer network restrictions (ADR-031).
- Release verification: CI run 47802724269 passed `scripts/check.sh`, the history secret scan and `scripts/build.sh`; signed release run 47805180635 published [v0.4.11](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.11). Tagged Windows release run 47806850969 built the 4.91 MiB installer, passed the same lifecycle smoke test, and attached the `.exe` and `.sha256` assets.

## Steadier tests and idle measuring (0.4.1, 2026-12-06)
Found: CI on main failed at random on two timing tests (`performance::reduced_level_keeps_a_slot_for_interactive_work`, a 450 ms bound; `recovery::test_system_core_002_core_crash_after_effect_dispatch_is_reconciled_not_repeated`, a worker restarted by a 700 ms heartbeat limit); the same tests passed on the pull-request runs and on the next main run. Cause (probable, not proven): contention on the shared runner.
Changed: the first test now uses 2 s background tasks, a 1 s bound and an ordering check (the interactive task must finish before the background task already running); the second uses a 5 s heartbeat limit for this test only, a 30 s wait and prints the state on failure. The guarantees tested are unchanged. The load thread measures only while asked.
Run on Linux: both tests and the whole `recovery` file pass; clippy and fmt clean. Not run: repeated runs on a loaded macOS runner (the real proof is main staying green).
Measured on Linux: `jarvisd` start to socket in 73 ms; `jarvis-bench` core idle RSS 8.9 MiB, worker 2.1 MiB, paced p95 26 ms (not macOS figures).

## Provider key shapes, Windows release hand-over (0.4.2, 2026-12-06)
Found by reading the code: `secret_spans` knew AWS, GitHub, `sk-`, Google and Slack shapes but not NVIDIA `nvapi-` keys (the provider this app uses), Hugging Face tokens or Bearer credentials; the stored provider key is not registered as a canary, so a key echoed into a log line would have been written as is. Also found on the first real release: `windows-release` never ran, because `workflow_run` does not fire after a run started with the workflow token.
Changed: three new shapes with tests (`patterns.rs`, and an end-to-end log test); `windows-release.yml` is `workflow_dispatch` with a tag input, started by the release job (`actions: write`, still one `contents: write`), with a workflow invariant test.
Run on Linux: `cargo test -p jarvis-privacy` (all pass), `jarvis-check secrets` (PASS: the repository holds none of the new shapes), workflow test PASS, full workspace tests (only the known macOS-sandbox failure).
Not run: the hand-over itself; `v0.4.0` needs one manual start after this merges.

## Stored keys as registered secrets (0.4.3, 2026-12-06)
Built: `Classifier::register_live_secret` (shared by every clone through an `Arc<RwLock>`), called when a key is stored (`credential_set`) and when the cloud path attaches with a key already stored.
Run on Linux: `cargo test -p jarvis-privacy` (new clone-sharing test), `-p jarvis-core --test credentials` (the stored key is redacted from text), `--test cloud_ai` (4), clippy and fmt clean. Verified in the release list: `v0.4.2` carries both the `.dmg` and the Windows `.exe`, so the new hand-over works.
Not run: keys the owner saves through the real Keychain.

## Proactive: greeting by time, long-running tasks (0.4.4, 2026-12-06)
Built: `briefing_text_at` (greeting from local minutes), `Watch.minute` set by the loop from the notice policy's clock, a once-per-task notice after `LONG_RUNNING_MS` (10 min).
Run on Linux: `cargo test -p jarvis-core --test attention` (5 passed, including the greeting in both languages and the 10-minute notice with a real queued task and an injected clock), clippy and fmt clean.
Not run: on a real Mac.

## Project progress (0.4.5, 2026-12-06)
Built: `list_projects` adds `tasks_done` (tasks in state DONE); the Projects panel shows a bar and a percentage.
Run on Linux: `cargo test -p jarvis-core --test workspace the_project_list` (one finished and one running task give 1 of 2; an empty project gives 0), `npx vitest run` (178 passed), clippy and fmt clean.
Not run: on a real Mac.

## ADR-031 proposal (Windows worker isolation) — documentation only
- Added `docs/09-decisions/ADR-031.md`, Status: Proposed. No code. Not part of the ADR lock until the owner approves.
- Command run: `cargo run -q -p jarvis-check -- adr` → PASS adr.

- Owner approved ADR-031 (B then C, unsafe only in jarvis-winsandbox); status Accepted; `jarvis-check adr-lock` run, `jarvis-check adr` PASS. Still no code.

## 0.4.6 — jarvis-winsandbox, job object (ADR-031 step 1)
- New crate `crates/jarvis-winsandbox` (`unsafe` allowed only here and in `jarvis-winpipe`; `undocumented_unsafe_blocks` denied). Windows-only code; this Linux session cannot compile or run it.
- Commands run here: `cargo fmt --all`, `cargo clippy -q -p jarvis-winsandbox` (compiles as an empty crate off Windows), `cargo update -w --offline`.
- Tests (run only by the `windows` CI job, added to its test line): exit code of a confined worker; closing the job kills the worker. Result: see the PR checks.

## 0.4.7 — restricted token + low integrity (ADR-031 step 2)
- 0.4.6 evidence: on the `windows` CI job of PR #25, `jarvis_winsandbox` ran 2 tests, 2 passed (exit code, job close kills the worker).
- Commands run here: `cargo fmt --all`; `cargo clippy -q --offline --target x86_64-pc-windows-gnu -p jarvis-winsandbox --all-targets` (compiles and lints clean for Windows; cannot run it here); `cargo update -w --offline`.
- New tests (Windows CI only): restricted worker exit code; the restricted token read back with GetTokenInformation has the low integrity RID (0x1000); argument quoting. A first version of the label test ran `whoami` inside the worker and failed with exit 255 on CI (the worker has no standard handles); replaced by the direct token check.

## 0.4.8 — folder grant and Administrators deny-only (ADR-031 step 3)
- 0.4.7 evidence: PR #26 `windows` job green, `jarvis_winsandbox` tests passed (token integrity RID 0x1000 read back from the token).
- Commands run here: `cargo fmt --all`; `cargo clippy -q --offline --target x86_64-pc-windows-gnu -p jarvis-winsandbox --all-targets` (clean); `cargo update -w --offline`.
- New tests (Windows CI only): write outside a granted folder fails and leaves no file; write inside a folder granted with `grant_folder` succeeds; the Administrators group, when present, is deny-only in the restricted token.

## 0.4.9 — Windows confined run path, gated off (ADR-031)
- 0.4.8 evidence: PR #27 `windows` job green (folder grant tests, Administrators deny-only).
- Commands run here: `cargo fmt --all`; `cargo clippy -q --offline --target x86_64-pc-windows-gnu -p jarvis-winsandbox --all-targets` (clean); `cargo clippy -q -p jarvis-security --all-targets` (clean, Linux); `bash scripts/tests/workflow-test.sh` (PASS); `cargo test -q -p jarvis-security` on Linux: 17 passed, 6 failed — the 6 are the macOS-sandbox tests that need `sandbox-exec` and fail in this container regardless of this change. `jarvis-security` cannot be cross-compiled for Windows here (sqlite needs a Windows C compiler), so its Windows code is checked only by CI.
- Third CI run: the test command carried inner quotes that cmd.exe misparses after the argument quoting; removed (the temp path has no spaces). Second CI run: the confined-run test got exit 1 because `canonicalize` returns a `\\?\` path that cmd.exe rejects as its folder; the Windows branch now strips that prefix.
- A first CI run failed to compile because `jarvis-security/tests/plugin.rs` uses `std::os::unix`; the Windows step now runs `--lib` only.
- New tests: `jarvis-winsandbox` captured run and timeout; `jarvis-security` `windows_tests` (refused while the network is not confined; confined run captures output and writes only in its folder). Windows CI only.
- macOS `check` on the PR's second run failed in `test_communication_003...` (the last 2 events had not arrived after a fixed 600 ms drain on a loaded runner; nothing in this diff touches the core). Made robust: the final drain repeats until the last logged event has arrived or 20 s pass. `cargo test -q -p jarvis-core --test streams`: 10 passed.

## Offline Whisper.cpp push-to-talk (ADR-032, 2026-12-06)

- Added the pinned multilingual Whisper tiny Q5_1 model to the verified, owner-approved download catalog; added readiness to the Voice panel. The UI explicitly distinguishes local raw-audio processing from the existing responder policy: only recognized text may reach cloud AI when the owner has enabled it.
- Added the macOS-only `whisper-rs` recognizer and a `jarvis-mic` AVFoundation helper. The daemon starts the helper only through the existing permission-gated push-to-talk path, reports helper/model failures, and sends a completed transcript to the Voice conversation. Raw audio is not persisted; the recognizer buffer is capped at 30 seconds and cleared after use.
- Voice failures now publish a generic, empty-payload event and appear as an alert in the Voice panel; permission, helper, and recognizer error details are not persisted. A new listening attempt clears the alert.
- Added the helper to the native Swift package, release build and desktop app bundle; recorded the decision in ADR-032. `REQ-VOICE-001` remains partial.
- Follow-up verification: `cargo test -p jarvis-core` (all unit and integration suites passed, including an asynchronous microphone-open failure and its sanitized event); `cargo clippy -p jarvis-core --all-targets -- -D warnings`; `pnpm --filter jarvis-desktop test` (180 passed); `pnpm --filter jarvis-desktop typecheck`; `cargo fmt --all -- --check`.
- Other commands run for this slice: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml` (9 passed); `swift build --package-path native/JarvisNative -c debug --product jarvis-mic`; `swift build --package-path native/JarvisNative -c release --product jarvis-mic`; `pnpm --dir apps/desktop run build`; `git diff --check`; `cargo run -q --locked -p jarvis-check -- adr-lock`; `cargo run -q --locked -p jarvis-check -- adr`.
- Not run: actual model download, real microphone/TCC capture, transcription accuracy, latency, or a full signed/notarized app release. The native helper built successfully, but access and behavior need a real-device run.

## Shared dashboard motion refinement (owner request, 2026-12-07)

- Added a short entrance transition to Control Center page panels, smoother active-section marker and button feedback, and changed the HUD scan to a single entrance pass. The ambient grid is static while idle rather than continuously animating.
- Both the saved reduced-motion preference and the OS `prefers-reduced-motion` setting now disable all CSS animations/transitions and smooth scrolling; the main dashboard and avatar retain their existing state-specific reduced-motion behavior.
- Focused checks: `pnpm exec vitest run src/__tests__/theme.test.ts src/__tests__/hud.test.tsx src/__tests__/reactor.test.tsx` (3 files, 27 tests passed); `pnpm run typecheck`; `pnpm run build` (all exit 0).
- Browser check on the shared Vite UI at `/#demo`: opened Control Center, navigated to Autonomy, confirmed `control-panel-in` in normal motion and `none` under emulated reduced motion; the dashboard and Control Center screenshots were visually inspected.
- Full `scripts/check.sh` passed (16 UI test files, 181 tests; 5 Swift tests; configured repository checks). `JARVIS_PACKAGE_ALL=1 scripts/build.sh` also passed with the updated UI. `jarvis-check milestone M10` still fails on 35 carried requirements; this visual task does not close the milestone.
- No frame-rate, latency, or Windows Tauri runtime claim is made. The same React/CSS assets are shared by both desktop builds; Windows shell/installer CI is tracked separately.

## Windows core test triage (2026-12-08)
- Source: the `windows` job log of the latest main run (job 147020289128), 15 failing tests in the non-gating `jarvis-core` step.
- Causes read from the log: 14 tests need the macOS sandbox (`the macOS sandbox must be usable`), the Swift toolchain, or Unix programs (`/bin/cat`, `/bin/rm`, `/bin/sleep`, `/usr/bin/pgrep`). They are now `#[cfg(not(windows))]` (approvals 2, security 1, screen 2, workers 9); nothing changed for macOS, where they still run and gate.
- 1 real failure remains: `test_recovery_001_repeated_failures_quarantine_suspend_notify_and_can_resume` on Windows. Its assertion message now includes incidents, task states and the quarantine flag. Cause not yet known.
- Commands run here (Linux): `cargo fmt --all`; `cargo clippy -q -p jarvis-core --all-targets` (clean); `cargo test -q -p jarvis-core --test recovery` (8 passed). The Windows effect is only visible in the CI log.

## Voice static review (2026-12-08, owner asked to re-check before his own trial)
- Read `whisper.rs`, `wake.rs`, the `jarvis-mic` and `jarvis-wake` Swift helpers and their Info.plist/`sectcreate` settings. Found and fixed one real defect: `PcmBuffer::clear` zeroed the samples but kept their length, so a recognizer reused for a second utterance would transcribe old silence and hit the 30-second limit by accumulation; and the buffer was not cleared when transcription failed. Now it is emptied after every `finish`, success or error. New test `clearing_the_buffer_forgets_the_audio...`.
- Checked and found consistent: the mic helper converts to 16 kHz mono Int16 (what Whisper requires); the helpers carry `NSMicrophoneUsageDescription`; the wake helper requires on-device recognition and restarts its recognition task every 45 s.
- Not verifiable here: `whisper.rs` is macOS-only (`#[cfg(target_os = "macos")]`) and builds C++, so this Linux session could not compile or run the change or its test; the macOS `check` job is the evidence. Also not tried: a real microphone, TCC prompts, model download, transcription quality or latency on a Mac.

## Offline text corrector (unreleased)
- `crates/jarvis-core/src/polish.rs`: rule-based Italian/English corrector (accents, apostrophes, contractions, repeated function words, punctuation spacing, sentence capitals); links, paths, code, numbers untouched; idempotent; no model, no network, nothing stored.
- Used on the final dictated text (`voice.rs::finish`) and through the `text.polish` call behind the chat "Correct" button, which shows what changed and sends nothing.
- Commands run: `cargo test -q -p jarvis-core --lib polish` (8 passed), `cargo clippy -p jarvis-core --all-targets -- -D warnings` (clean), `pnpm exec vitest run` (184 passed), `pnpm exec tsc --noEmit` (clean).

## Speech text and reactor depth (unreleased)
- `speech.rs::speakable`: markdown marks, links ("link") and code blocks ("Code omitted.") are not read aloud; a pause is made between lines; plain sentences are unchanged. Tests: 2 unit tests; `--test speech` 10 passed.
- Static reactor (no-GPU picture): two-layer glow, depth ring, floating motes, core with a lit gradient and gloss, slow reflection arcs, colour changes ease over 600 ms; all animation stays off under reduced motion. The GPU hologram is unchanged. Seen only in a Linux Chromium screenshot of the hologram view; the static picture was not photographed.
- Commands run: `pnpm exec tsc --noEmit` (clean), `pnpm exec vitest run` (184 passed), `cargo clippy -p jarvis-core --all-targets -- -D warnings` (clean).

## Sentence end in dictation (unreleased)
- Cause of cut sentences: the speech detector ended an utterance after 200 ms of silence. The session loop now uses `Vad::conversational()` (700 ms); `Vad::standard()` (200 ms) is unchanged and still proves the detector requirement. Two test fixtures got longer silences (wake tone then 800 ms, closing quiet 1000 ms); no assertion was weakened.
- Not done: Whisper parameters (language hint, vocabulary prompt, beam search): `whisper.rs` builds only on macOS and the whisper-rs sources are not available offline here, so the API could not be checked; left for a macOS run.
- Commands run: `cargo test -p jarvis-core --test voice` (13 passed), `cargo clippy -p jarvis-core --all-targets -- -D warnings` (clean).

## Narrow windows (unreleased)
- Below 80 em the main screen stacked its panels over the core (fixed-height grid row). The core now comes first and the panels scroll underneath (`.hud` scrolls, `.stage` ordered first). Checked in a Linux Chromium screenshot at 1100 px wide (no overlap); `vitest` 184 passed. The 700 px view was captured but not inspected, and no macOS or Windows window was seen.

## Speaking voice choice (unreleased)
- New: `get.voices` (macOS `say -v ?`, parsed by `speech::parse_voices`, unit-tested; empty elsewhere), `speech.preview` (a fixed sentence, no caller text), `get.speech`, and `voice.choose` (voice and speed only). `set.speech` stays out of the shell's list because it can change the cloud fallback; the existing test that forbids it passed unchanged, and a new assertion shows `voice.choose` ignores a `cloud_fallback` key. Control Center > Voice has a voice list, a speed slider and a Preview button.
- Commands run: `cargo test -p jarvis-core --test voice --test speech` (13 and 10 passed), `--lib` (22 passed), `pnpm exec vitest run` (185 passed), `tsc --noEmit`, clippy clean. Not heard on a real Mac; the list is empty on Linux.

## Release 0.4.14
- Version raised from 0.4.13 in `Cargo.toml`, the Tauri crate, `tauri.conf.json` and `package.json`; contents are the merged PR #32 work recorded above (CI check, windows and installer were green on its last commit). The release is created by `auto-tag.yml` after CI passes on main.
- CI on PR #33 failed once in `test_voice_001_the_wake_word_starts_an_utterance...` (voice suite took 70 s on the runner): the wait for speech after the wake word is wall-clock time and the loaded runner paced frames slowly, so the product's 5 s give-up fired. The test now allows 60 s; the give-up is still covered by `a_cancelled_utterance_yields_nothing_more_and_a_quiet_wake_is_given_up`. Product code unchanged. Local: 13 passed on three runs.
## Whisper decoding settings (unreleased)
- `whisper.rs`: beam search (size 5) instead of greedy decoding, blank suppression, and a fixed initial prompt ("Ciao Jarvis, come stai? Hello Jarvis, how are you?") so the name and punctuation are spelled consistently; the language is still auto-detected. The prompt contains no user text.
- Written from memory of the whisper-rs API: this file builds only on macOS and the crate sources are not available offline here, so only the macOS `check` job can show it compiles. Accuracy and speed on a real Mac were not measured; beam search is slower than greedy, so latency needs a trial.

## Google sign-in callback read (fix after the 0.4.14 merge)
- CI on `main` (merge of #33) failed once in `signing_in_asks_for_one_read_scope...` with "the sign-in answer was not valid"; the same code had passed on the PR. Cause: the loopback receiver in `google.rs` used one `read` for the whole request, so a request that arrives in pieces on a busy machine was rejected as invalid. `auto-tag` skipped, so v0.4.14 was not created.
- Fix: `read_request_head` reads until the blank line (4096 bytes at most, same read timeout). New unit test feeds a request 7 bytes at a time. The validation of the callback (state, code, scope) is unchanged.
- Commands run: `cargo test -p jarvis-core --lib head_tests` (1 passed), `--test google` three times (3 passed each), clippy clean. A one-time re-run of the failed CI job was also requested.

## Release 0.4.15 (fixes from the owner's trial of 0.4.14)
- Correct button: `text.polish` is an effectful call by the core's rule (not a `get`/`ping`), so it needs an idempotency key; the window now sends one. Test `the_correction_call_needs_a_key...` (refused without a key, correct text with one).
- Script Editor: the only code that can open it is the `osascript` notifier (`notify.rs`). It is now off unless `jarvisd --os-notify`; the cause is the known macOS attribution of such banners, not reproduced here (Linux).
- NVIDIA: `map_status` keeps the body out of the message and now names the status (402 quota, 410 gone, other: the number). Test extended in `codecs.rs`. The owner's real status code is unknown.
- Dashboard: Chromium screenshots at 1440x900 and 1280x720 show the side columns top-aligned and beside the core. `vitest` 185 passed.
- Commands run: `cargo test -p jarvis-gateway --test codecs`, `-p jarvis-core --test voice` (14 passed), `pnpm exec vitest run`, `tsc --noEmit`, clippy `-D warnings` clean.

## Release 0.4.16 (native notifications)
- Owner approved (2026-12-08) the new dependency `tauri-plugin-notification` 2 in the shell. `main.rs` registers it and the existing 5 s approvals poll shows one banner when the pending count grows (also at start if some are pending). Fixed text only.
- Commands run: `cargo add tauri-plugin-notification@2`, `cargo update -w --offline` (root and src-tauri), `cargo fmt --all`, `jarvis-check all`. `cargo check` of the shell was NOT possible here (crates not available offline, no webkit); the macOS/Windows CI jobs are the only compile evidence. Banner behaviour unverified on real systems.

## Release 0.4.17 (chat workspace and health check)
- Health check on Linux: `cargo test --workspace` passes except 3 `jarvis-cognition` pipeline tests that need `/usr/bin/sandbox-exec` (macOS only; `Sandbox::system()` fails closed on Linux, as designed). The same tests pass in the macOS CI job. `clippy -D warnings`, `tsc --noEmit` clean.
- Chat: tests `Enter sends, Shift+Enter...` and `shows the owner's message at once...` written first (failed), then `Workspace.tsx`. `vitest` 187 passed. Real provider answers, voice and layout on a Mac were not tried here.
- Commands run: `cargo test --offline --workspace`, `cargo clippy --offline --workspace --all-targets -- -D warnings`, `pnpm exec tsc --noEmit`, `pnpm exec vitest run`, `cargo fmt --all`, `jarvis-check all`.
- Chat additions (search, copy, time, conversation picker/new): tests written first, then code; `vitest` 191 passed, `tsc` clean. The core already creates a conversation when none is named (`workspace.rs` add_message), so no core change.

## Release 0.4.18 (connectors panel, provider hints)
- Tests first in `overview.test.tsx` (connector rows with links, last problem with hint, `hintFor` known/unknown) and `workspace.test.tsx` (chat error carries the hint); then `core/hint.ts`, `Overview.tsx`, `ControlCenter.tsx`, `Workspace.tsx`. `vitest` 194 passed, `tsc` clean. One existing assertion was widened because "Not ready" now appears in the card and the connector row.
- Not done: opening message links (needs owner decision: new capability). Not tried on a real screen.

## Release 0.4.19 (orchestrator, default model)
- Finding: `curl https://integrate.api.nvidia.com/v1/models` (public, no key) lists 32 models and does not contain `meta/llama-3.3-70b-instruct`. That explains the provider error of the owner's trial. Other models in the list were used for the new default.
- Tests first: `jarvis-gateway/tests/config.rs` (`key_from` shares the family key and is refused for unknown, self, chained or other-host entries; red before the loader change), `jarvis-core/tests/cloud_ai.rs` (model chosen by request kind, fallback after a 410, total failure lists models, Test connection names the failing model), `control.test.tsx` (models list). Results: `cargo test -p jarvis-gateway` all passed, `--test cloud_ai` 8 passed, `vitest` 195 passed, clippy `-D warnings` clean.
- Shell test `the_retired_default_model_is_replaced_once_with_a_backup...` was written but cannot be built here; only the CI macOS/Windows jobs compile it.
- On this Linux machine `cargo test --workspace --no-fail-fast` also fails tests that need macOS (sandbox-exec, launchd, Swift helpers, pmset) in cognition, approvals, launchd, plugin_sandbox, screen, security, workers, governance and thermal; none touch the AI path and the macOS CI runs them.
- Not tried: a real answer from any NVIDIA model.

## Release 0.4.20 (Test connection per model, platform separation)
- Probe: `POST /v1/chat/completions` with an invalid key: `meta/llama-3.3-70b-instruct` -> 410 "reached its end of life on 2026-08-26"; the three new ids -> 403 "Authorization failed" (key check comes first, so their chat was not exercised).
- Test first: `the_connection_test_checks_every_model_and_reports_each_failure_but_fails_only_when_none_answers` (cloud_ai.rs) and the control test for partial failure; `cargo test -p jarvis-core --test cloud_ai` 8 passed, `vitest` 196 passed.
- Separation: `scripts/tests/workflow-test.sh` extended (ci has no Windows job and is named `ci`; ci-windows has no secrets, no write, no macOS) and passes. `ci-windows.yml` and the edited `tauri.conf.json` are exercised only by GitHub Actions; the macOS `check` and Windows `installer` jobs on this PR are the evidence.

## Release 0.4.21 (answers drawn as Markdown)
Commands run in this Linux session (macOS/Windows code is checked by CI):
- `cargo test --offline -p jarvis-core --test cloud_ai --test workspace`: 8 and 10 passed. The extended test asserts that the user's message is `text` and the answer `markdown`, and that the second turn still carries the first answer as history (it failed first: the history query only accepted `text`; fixed to `text` and `markdown`).
- `cd apps/desktop && npx vitest run`: 196 passed (the design-system test rejected a hex colour in my first CSS; replaced by a token). `npx tsc --noEmit`: clean.
- Links: `cargo test --offline -p jarvis-core --lib link` (address checks: 3 accepted forms, 18 refused forms including `javascript:`, `file:`, `mailto:`, user-name tricks, non-ASCII host, overlong); UI (vitest, now 200 passed): Open button only for http/https, the dialog shows domain and full address, focus on Cancel, nothing opens on Cancel/Escape, `mailto`/`javascript`/`file` get no button, a refusal from the core is shown. The existing attack corpus still passes (no provider means no button).
- Not verified: how it looks in the real window; that the real browser opens on macOS (`/usr/bin/open`) and Windows (`rundll32`) — no way to run either here. Speech already strips Markdown marks (`speakable`), so no change was needed there.

## Release 0.4.22 (appearance, palette, code copy, models panel)
Commands run in this Linux session (the interface is checked here; macOS/Windows packaging by CI):
- `cd apps/desktop && npx vitest run`: 212 passed (new: appearance, palette, code copy, link dialog kept, models panel). `npx tsc --noEmit`: clean.
- Found while testing: a Copy button inside rendered content broke the attack-corpus audit (no buttons in untrusted content), so the Copy button exists only where a screen allows it (Workspace), as with the Open button for links.
- Not verified: how it looks in the real window; Cmd+K inside the packaged macOS app (a key the webview may use for itself); system light/dark switching in the real app.

## Release 0.4.23 (the gate and the release move to Windows)
Commands run in this Linux session (the workflows themselves only run on GitHub):
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean on Linux.
- `cargo test --workspace --locked --no-fail-fast` on Linux: 119 test binaries pass; the failures are in `jarvis-core` (approvals, launchd, plugin_sandbox, screen, security, workers), `jarvis-host`, `jarvis-security --lib` and `jarvis-cognition` (they need the macOS sandbox, launchd, Swift helpers or pmset). So the Linux job excludes those four crates and the Windows job tests the core (the last Windows run passed the whole `jarvis-core` suite).
- `scripts/tests/ci-sign-test.sh` fails on Linux (BSD `stat -f`): it belongs to the macOS signing script and is not in the Linux job.
- `cd services/cognition && uv run --locked python -m unittest discover -s tests`: 11 passed.
- `bash scripts/tests/workflow-test.sh`: PASS (rewritten for the new workflows); all workflow files parse as YAML.
- Not verified: every workflow run (the Windows gate with the desktop shell tests, the Linux job with `pip install uv`, `windows-release`, `mac-preview`). Evidence will be the CI run of the pull request and the release after the merge.

## Slice 2a: macOS files removed (ADR-034)
- `git push origin origin/main:refs/heads/archive/macos-0.4.21` created the archive branch at `811ab55` (the v0.4.21 merge); `git ls-remote` shows it.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`: clean after removing the Swift-dependent tests and their imports.
- `cargo run -q --offline -p jarvis-check -- all`: all PASS (ADR lock regenerated because ADR-034 named the archive branch).
- `bash scripts/tests/workflow-test.sh`: PASS, now also fails if `release.yml` comes back.
- Not verified here: the Windows build after the removal (CI).

## Slice 2b, first part (ADR-034)
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`: clean; `jarvis-check all`: PASS; `cargo test -p jarvis-ipc` and `-p jarvis-core --lib` on Linux: see CI.
- Not verified here: the Windows build and the Windows opener (`rundll32`); CI is the evidence.

## Slice 3 part 1: files tool, read side (ADR-035)
- Tests written first (`crates/jarvis-tools/tests/files.rs`, 7 tests: read/offset/UTF-8 cut, refusals, locked secrets, search, bounds, link escape) failed 7 of 7, then passed after the code.
- `cargo test -p jarvis-tools -p jarvis-agents`, `cargo test -p jarvis-core --test tools --test workflows` (Linux): pass. Existing catalogue tests updated for 22 tools / 3 implemented (not weakened: counts only).
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`: clean; `jarvis-check all`: PASS.
- Not verified here: Windows behaviour (junctions, reserved device names, 8.3 names, ADS). The Windows job is the evidence; these cases are still to be added as Windows-only tests.

## Slice 3 part 2: changing files with approval (ADR-035)
- Tests written first: `crates/jarvis-tools/tests/files_write.rs` (7: names, create, outside/locked, link escape, replace + backup, prune, move) and `crates/jarvis-core/tests/files_approval.rs` (7: refusals ask nothing, create waits for the owner and runs once, denial cleans up, write keeps the old version, content changed after the request is refused, move never replaces, folder swapped for a link is refused). Both files failed to compile or ran red before the code, then passed.
- Linux, exact commands: `cargo test -p jarvis-tools --test files_write`, `cargo test -p jarvis-core --test files_approval --test tools --test core_actions --test workflows`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo run -q --offline -p jarvis-check -- all`: all pass.
- Known limit: the path is resolved again just before the operation, but between that check and the rename a swap is still theoretically possible (the ADR's handle-based check is not done yet); the test for a swap between request and grant passes.
- Not verified here: Windows (CI), the interface, delete to the Recycle Bin.

## Slice 3 part 3: delete to the Recycle Bin (ADR-035)
- Tests first: `files_write.rs` (2 new: sizing and refusals, link never followed), `files_approval.rs` (1 new: delete asks first, expects `Executed` on Windows and `Failed` with the file kept elsewhere), `jarvis-winpipe::shell` tests (a file really lands in `$Recycle.Bin` and not elsewhere; non-plain, UNC and too-long paths are refused). 
- Linux: `cargo test -p jarvis-tools --test files_write`, `cargo test -p jarvis-core --test files_approval`: pass. Windows target: `cargo check` and `cargo clippy -D warnings --target x86_64-pc-windows-gnu -p jarvis-winpipe --all-targets`: clean (compiled, not run).
- New CI step on the Windows job runs `cargo test -p jarvis-tools --test files --test files_write`. Not verified until that job runs: the Recycle Bin call, and the Windows path rules for the files tool.

## Slice 3 part 4: folders the owner allows (ADR-035)
- Tests first: `crates/jarvis-core/tests/files_folders.rs` (4: added only after approval and kept across a restart; a denial adds nothing; whole drive, home, data folder, parent of it, relative, missing, file, `..` all refused; removal without asking, configuration folders not removable). It failed (store version gate) until `LATEST` was raised to 41.
- Linux: `cargo test -p jarvis-store`, `-p jarvis-core --test files_folders --test files_approval --test tools --test core_actions`, clippy, `jarvis-check all`: pass.
- Not verified here: Windows system-folder refusal (`SystemRoot`, `ProgramFiles`) and drive-root detection on a real Windows path; the Windows job runs this test file.

## Slice 3 part 5: Files page (ADR-035)
- Tests first: `apps/desktop/src/__tests__/files.test.tsx` (7: no folder yet and ask to allow; remove only owner folders; browse and plain-text preview with no elements from content; search; the five change requests only ask; Windows separators; axe) all failed before `Files.tsx` existed, then passed. The brand test's navigation list gained "Files". `tool.run`, `file.request`, `folder.request`, `folder.remove` are now in the shell's `ALLOWED` list and its test checks that the rest stay closed.
- `npx vitest run` in `apps/desktop`: 221 passed; `npx tsc --noEmit`: clean. `fs.list` returns `dirs` (test in `crates/jarvis-tools/tests/files.rs`).
- Not verified here: the real window (Tauri) and Windows (CI); the page has not been looked at by a person yet.

## Slice 4: AppContainer (ADR-031 step C)
- Tests first (Windows only, `crates/jarvis-winsandbox/src/appcontainer.rs`): runs and reports its exit code; profile name validation; read-only grant reads but cannot write; read-write grant writes; an ungranted folder cannot be read; no network, not even loopback (a control run of the same `curl.exe` under the restricted token must reach the local server, the container run must not and the server must see no connection); a runaway worker stops at the timeout; a missing program is an error (fail closed).
- Code: `AppContainer::open` (create or derive the SID, no capabilities), `grant(dir, write)` (ACL entry for the container SID merged into the folder DACL, plus the low-integrity label for write), `run_captured_in` (CreateProcessW with `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, same job object). The capture loop and the job adoption are shared with the restricted-token path.
- Linux session: `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winsandbox --all-targets -- -D warnings`: clean (type-checked, not run). Not verified until the Windows CI job runs the new tests. Nothing calls it yet: wiring it into `tool.run` is slice 5.

## Slice 5: programs and commands (ADR-036, accepted 2026-12-09)
- Tests first: `crates/jarvis-tools/tests/proc.rs` (13: request defaults and limits, approval-size limit, 24 refused commands, ordinary commands not refused, program resolution, working folder inside an owner folder, link escape, secret anywhere below the folder, too big or too deep, what the owner reads, the worker environment built from nothing). Two real bugs found by them and fixed: `cipher /w` as the program itself, and PowerShell `-ec`/`.DownloadString(` forms.
- `crates/jarvis-core/tests/proc_approval.rs` (6: off or refused asks nothing, a secret in the folder, the whole command is shown and nothing starts before the grant, denial and single use, the audit holds the command not the output, result ids). On Linux a grant ends `Failed` and starts nothing; the Windows job expects `Executed` with the real output.
- Windows (`jarvis-winsandbox`): `run_isolated` (container, grants, private TEMP, explicit environment, grants removed afterwards) with tests for revoke, environment (no `USERPROFILE`/`APPDATA` leak) and cleanup. Type-checked with `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winsandbox --all-targets -D warnings`: clean. `jarvis-core` cannot be type-checked on that target here (sqlite needs a mingw C compiler), so its small Windows branch is proven only by the Windows job.
- Linux: `cargo test -p jarvis-tools --test proc`, `-p jarvis-core --test proc_approval`, clippy `-D warnings`: pass.
- Found while running the whole `jarvis-core` suite on Linux: `approvals` (2 tests) and `plugin_sandbox` (1) fail because they need the macOS sandbox and Unix tools; they are `cfg(not(windows))` leftovers of the removed macOS path (not caused by this slice; not checked on `main`). They belong to the 2b clean-up list, not to be skipped silently.
- Known limit: a read-write grant also puts the low-integrity label on the folder, and the label stays after the grant is revoked (the ACL grant itself is removed). Recorded for ADR-031.
- First Windows run of the core test (CI run 48351689453) failed: the program could not be started in the container, `os error 203` (ERROR_ENVVAR_NOT_FOUND). Cause not proven; the working theory is that starting an AppContainer process looks for profile variables that the minimal environment lacked. Change: `LOCALAPPDATA`, `APPDATA`, `USERPROFILE` now point at the private temporary folder (never the real profile), errors name the stage that failed, and later Windows test steps run even if an earlier one failed so one failure no longer hides the rest. Whether this fixes it is shown only by the next Windows run.
- Commands page (`Commands.tsx`, `commands.test.tsx`, 5 tests: needs a folder first, only asks and sends the exact command once, no result before approval then plain-text output with no elements from it, a core refusal, axe). `npx vitest run`: 226 passed; `npx tsc --noEmit`: clean. Not looked at in the real window.

## Slice 6a: the agent loop engine (ADR-037, accepted 2026-12-09)
- Tests first: `crates/jarvis-core/tests/agent_loop.rs` (13, with a scripted model): only a single JSON object is an action (11 malformed forms refused); a normal run reads then answers with the result wrapped as untrusted data; one bad step is corrected and two in a row end the run; unknown tool, tool outside the role, missing/extra/non-text arguments never run anything; step limit (12), repeat guard, stop button (a stopped run asks the model nothing); a model that cannot answer ends the run (no fallback); a result from a folder without the switch is kept from the model but shown to the owner, and sent when the switch is on; text inside a file cannot give the model a tool its role lacks; a big result is cut at 20 KiB; a change waits for the owner and the run goes on after a grant; a decline does nothing and the model is told; stopping while waiting cancels the approval so it cannot be granted later; the audit holds targets and outcomes, never content. One run of the tests failed on the first attempt (the cancel-on-stop path was not applied because my edit missed a formatted block); fixed, then 13 passed.
- Linux: `cargo test -p jarvis-core --test agent_loop`, `cargo clippy -p jarvis-core --all-targets -D warnings`: pass.
- Not done yet (slices 6b to 6d): the cloud adapter for `Model`, the per-folder "may be sent to the cloud model" switch (the engine takes it as a function), the Agent page with the live trace, the role presets, the coordinator. The 5-minute and per-step time bounds are in the engine; the per-step 30 s model deadline belongs to the cloud adapter.

## Slice 6b and 6c: cloud adapter, per-folder switch, Delegate page, roles (ADR-037)
- Tests first: `files_folders.rs` +2 (the switch is on only after the owner approves, a denial leaves it off, only an allowed folder, nothing outside it or by `..`, off at once without asking, remembered across a restart, removed with the folder); `agent_run.rs` 5 (needs a known role, a goal, tools on, and the cloud for the real model; runs in the background and its steps can be watched; one run at a time and Stop; the emergency stop ends a run; roles only narrow: planner has no tools, finance, cybersecurity and researcher are read-only, designer runs no programs); `agent_loop.rs` still 13. Interface: `agent.test.tsx` 6 and 2 new Files tests; `npx vitest run`: 234 passed, `tsc` clean.
- Fixed by the tests: a Stop or an emergency stop that arrives while the model is thinking now wins over its answer (it used to let a final answer through).
- Migration 42 `folder_cloud`. IPC: `folder.cloud`, `agentrun.start`, `agentrun.stop`, `get.agentrun`, all four opened to the window (it can only ask, start a goal or stop).
- Interpretation to confirm with the owner: the cloud adapter does not apply the chat rule that holds source code back, because the owner chose per folder what may be sent; the gateway's own secret filter still runs. The real cloud call is not tested here (no paid API in CI): the owner checks it with Test connection and a first small goal.
- Linux: `cargo test -p jarvis-core --test agent_run --test agent_loop --test files_folders`, clippy `-D warnings`: pass. Not verified: Windows, the real window, the real model's compliance with the JSON protocol.

## Slice 6d: coordinator (ADR-037)

Date: 2026-12-09, Linux session (the Windows behaviour of the tools underneath is proven by CI, not here).

What changed: the `planner` role is now the coordinator. It may reply `{"spawn": role, "goal": text}`; the core runs that
specialist through the same loop, same model, same stop flag, and gives its answer back as `<untrusted-data tool="spawn">`.
One budget for the whole tree (12 model calls, one 5-minute clock), depth 1, at most 3 sub-agents, only the planner may
spawn, never a planner or an unknown role, a repeated spawn ends the run. Sub-agents keep only their own role tools and their
changes still wait for the owner. Stop and the emergency stop end the whole tree. Every step now records `by` (the role).

Tests (6 new in `crates/jarvis-core/tests/agent_loop.rs`, written first and seen failing to compile before the engine change):
hand-off and untrusted wrapping; only the planner spawns; at most 3; shared 12-call budget (model asked exactly 12 times);
sub-agent tools and approvals; stop stops the tree.

Commands run:
- `cargo test -p jarvis-core --test agent_loop --test agent_run` -> 19 + 5 passed
- `cargo clippy -p jarvis-core --all-targets -- -D warnings` -> clean
- `cargo fmt -p jarvis-core`
- `npx vitest run` (apps/desktop) -> 234 passed; `npx tsc --noEmit` -> clean

## Windows CI result for d4c8a4c (run 48354738777) and the fixes

`proc_approval` (6 tests) now passes on Windows: the container launch works with the profile variables. Three failures remained:
- `a_runaway_worker_is_stopped_at_the_timeout...`: the test used `ping`, which ends at once inside a container with no network. Now a pure cmd busy loop.
- `an_isolated_run_cleans_up_after_itself`: the working-folder grant was written after the TEMP grant while TEMP sits inside the folder, so the folder's inheritance pass could overwrite it. The folder is now granted first, TEMP last, revoked in reverse; the failure message now includes stderr.
- `the_worker_environment_is_built_from_nothing`: test bug, Windows reports `COMSPEC` for `ComSpec`; compared case-insensitively.
Local proof is only `cargo test -p jarvis-tools --test proc` and the windows-gnu type-check; the result is pending the next CI run.

## Slice 7a-1: web reading rules (ADR-038 accepted, owner approval 2026-12-09)

`crates/jarvis-tools/src/web.rs` holds only the pure rules; the network sits behind a `Resolver` and a `Transport` trait.
Tests (`crates/jarvis-tools/tests/web.rs`, 11, all synthetic, no network): accepted/refused address shapes (28 bad forms incl.
credentials, ports, IP literals in decimal/hex/short form, local names, non-ASCII, too long); 35 blocked and 8 allowed IP
addresses (loopback, private, link-local/metadata, CGNAT, documentation, Teredo, 6to4, NAT64, IPv4-mapped); redirects
(same scheme only, rechecked, at most 5); content types; HTML to text (scripts, styles, comments, hidden elements,
`noscript` removed; entities; links listed only if safe); broken HTML does not hang; the fetch loop connects only to the
checked address, refuses a name with any internal address before any connection, and rechecks every redirect.
Commands: `cargo test -p jarvis-tools --test web` -> 11 passed; `cargo clippy -p jarvis-tools --all-targets -- -D warnings` -> clean.
Not done yet: the core integration (approval, allowlist, taint), the real network transport, the UI.

## Slice 7a-2: web reading in the agent loop (ADR-038)

The tool `web.fetch {url}` (Researcher and Programmer only) is in the agent loop. `crates/jarvis-core/src/web.rs`: `attach_web(WebNet)`
(resolver + transport, none attached = "not set up"), the owner's host list (migration 43 `web_hosts`; adding a host is an approval,
removing is not; IPC `web.host`; `tools_status.web_hosts`), `web_request` (always an approval showing the exact address, 300-character
summary limit), `web_read_now`, `run_web` (result file like programs). Rule in the loop: a listed host is read directly only while the
run is not tainted; a run is tainted once the model was shown a local read or program output (a result kept from the model does not
taint); every other read asks; at most 6 pages per run; a refused address neither asks nor connects; the audit keeps the host only;
pages are never withheld by the folder switch (public data) and are wrapped as untrusted data. The UI (Delegate page) has a "Web pages"
card: list, Allow host (approval), Remove.
Tests: `crates/jarvis-core/tests/agent_web.rs` (12), `apps/desktop` agent.test.tsx (+1); `agent_run.rs` updated: the researcher is read-only
plus `web.fetch`.
Commands run: `cargo test -p jarvis-core --test agent_web --test agent_loop --test agent_run --test proc_approval --test files_folders` -> all passed;
`cargo test -p jarvis-store` -> 22 passed (migration up/down for 43); `cargo clippy -p jarvis-core -p jarvis-store -p jarvis-tools --all-targets -- -D warnings`
-> clean; `npx vitest run` -> 235 passed; `npx tsc --noEmit` -> clean. The Tauri shell tests cannot run offline here (missing crate), the allowlist
edit (`web.host` open; `web.request`/`web.fetch` closed) is checked by CI only.
Not done: the real network transport (7a-3) and wiring it in `jarvisd`.

## Slice 7a-3: the real network for web reading (ADR-038)

`crates/jarvis-gateway/src/web_net.rs`: `SystemResolver` (system lookup, abandoned after 8 s) and `HttpsGet` (ureq: https only, no redirect, no proxy,
no cookies, fixed `JARVIS/<version>` agent, GET only, connects only to the one address the core already checked through a pinned resolver, 15 s,
reads at most 1 MiB + 1 byte, downloads nothing for a non-200 answer). Wired in `jarvisd` through `attach_web`.
Local proof is limited to a unit test (localhost resolves to loopback, a closed port is a quick plain error) and the type/lint checks:
`cargo test -p jarvis-gateway` passed, `cargo clippy --workspace --all-targets -- -D warnings` clean, `jarvis-check deps` and `docs-status` pass.
**Not proven:** a real page fetched over TLS from the owner's PC; that is the owner's check (set Cloud AI, allow a host, ask the Researcher to read a page).

## Windows CI result for e4fc4bb (run 48361023678) and the TEMP finding

The diagnostic output showed the cause of `an_isolated_run_cleans_up_after_itself`: **Windows sets an AppContainer process's `TEMP` and `TMP` itself**, to
`%LOCALAPPDATA%\Packages\<profile>\AC\Temp`, built from the `LOCALAPPDATA` in the worker's environment block; the `TEMP` value we pass is overridden.
That folder did not exist, so every write to `%TEMP%` failed ("path not found"). Fix: `run_isolated` creates that folder inside the private TEMP, after
the grant so it inherits it (production already points `LOCALAPPDATA` at the private TEMP); the test now uses that environment. Result pending the next CI run.
Also in that run: `capture::a_grant_that_expires_while_streaming_ends_the_capture` failed once ("the permission has expired": a 400 ms grant against a
loaded runner, the whole capture file took 49 s). It is an old timing test unrelated to this work; it passed in the three earlier runs of this branch. Not
skipped or changed; the next run decides whether it is a flake (one rerun allowed) or a regression.

## Slice 8a-1/8a-2: looking at windows (ADR-039 accepted, owner approval 2026-12-09)

`jarvis-tools::ui`: the policy (denied programs incl. JARVIS itself by process id and name, windows the core did not list cannot be looked at, password fields never show a
value, off-screen/empty/bad-id elements dropped, 300 elements / 20 KiB / 200-character text caps, control characters flattened) behind a `Ui` trait; 6 tests.
`jarvis-core::ui`: `attach_ui`, the owner's switch "screen text may be sent to the cloud model" (migration 44 `ui_settings`, off by default, ON needs an approval,
OFF none; IPC `ui.cloud`; `tools_status.screen_cloud`), tools `ui.windows` and `ui.look` in the agent loop (roles: programmer, system, game developer, researcher,
game designer), results withheld from the model while the switch is off, a result the model saw taints the run (so every web read asks), audit = tool and outcome
only. 7 tests in `crates/jarvis-core/tests/agent_ui.rs`. UI: a "Screen" card in Delegate with the switch (+1 test).
Commands run: `cargo test -p jarvis-tools --test ui` -> 6; `cargo test -p jarvis-core --test agent_ui --test agent_loop --test agent_run --test agent_web --test proc_approval`
-> all passed; `cargo test -p jarvis-store` -> 22; `cargo clippy --workspace --all-targets -- -D warnings` -> clean; `npx vitest run` -> 236 passed; `npx tsc --noEmit` -> clean.
**Not done:** the real helper (`jarvis-uia`, crate `jarvis-winui`) that does the UI Automation calls, so on a real PC `ui.*` answers "not set up" until it exists (8a-3);
acting (`ui.invoke`, `ui.type`, `ui.key`, indicator, kill key) is 8b.

## Slice 8a-3: the Windows helper for UI Automation (ADR-039)

New crates: `jarvis-uiwire` (no unsafe: the policy, the outline and the one-line JSON wire format, moved out of `jarvis-tools`, which re-exports it as `jarvis_tools::ui`) and
`jarvis-winui` (the third crate allowed `unsafe`, with `undocumented_unsafe_blocks = deny`; lib + the program `jarvis-uia`: one request line on stdin, one answer line on stdout, exits).
`jarvis-winui` lists visible, un-cloaked, un-owned, titled top-level windows (program name from the process image) and walks one window's UI Automation control view
(depth 12, 3000 elements, 8 s), reading name, control type, enabled/focus/off-screen, the Value of ordinary text boxes, and the password flag (an error reading it counts as a password).
The core side: `jarvis-core::uia::UiaHelper` (one process per request, 12 s deadline, 2 MiB cap, kills a hang, plain errors that carry nothing from the helper), `jarvisd --uia-helper PATH`,
the desktop shell passes it when `jarvis-uia.exe` sits next to the app, `scripts/build-windows.sh` builds and ships it as a sidecar. The outline also hides the value of a text box whose name says it is a
secret (password, PIN, token, OTP, CVV, ... as words) even if the program did not flag it.
Commands run (Linux): `cargo test -p jarvis-tools --test ui` -> 10 passed (policy + wire: round trip, hostile answers capped, missing flags mean "password / off-screen / empty");
`cargo test -p jarvis-core --test uia_helper` -> 4 passed (answers, hang stopped at the deadline, flood/lie/failure/missing helper); agent_ui/agent_loop/agent_run/agent_web all pass;
`cargo check` and `cargo clippy -D warnings` of `jarvis-winui` for `x86_64-pc-windows-gnu` including its tests -> clean; `cargo clippy --workspace --all-targets -- -D warnings` -> clean; `jarvis-check all` -> PASS.
**Not proven here:** that the COM calls work. The CI job step "Windows screen helper" runs `crates/jarvis-winui/tests/own_window.rs`: it creates its own window (an edit box, a password edit box, a button), runs the real `jarvis-uia`,
and expects the window to be listed, the controls read, the password value absent and a never-listed handle refused; if no interactive desktop exists it fails with BLOCKED rather than passing.

## Windows CI result for slices 4 to 8a (run 48369633242, commit 741bfbf)
- Jobs `portable`, `windows` and `installer` all passed. In the `windows` job: `jarvis-core tests` passed, `appcontainer::tests::an_isolated_run_cleans_up_after_itself` passed (the AppContainer TEMP folder fix), the confined run path passed, and the new step "Windows screen helper" passed: `the_helper_lists_a_window_reads_its_controls_and_hides_a_password` ran against a window the test creates (a desktop was available on the runner).
- Earlier run 7a7db0a failed `jarvis-core tests` on three timing tests (`test_voice_002_interrupting_stops_the_speech_and_forgets_what_was_waiting`, `a_stop_that_comes_while_a_voice_is_still_starting_wins`, `test_communication_003_a_client_that_keeps_disconnecting_sees_every_event_once_in_order`); they passed on the next run with no code change to them. Treated as slow-runner timing, not fixed at the root: if they recur, tighten them.
- The `installer` job failed once on 93c3a1a ("application directory remained after uninstallation") and passed on 741bfbf and on three earlier runs; it has `continue-on-error`. Unexplained; watch for repeats.
- Still not proven: real TLS fetch (`web.fetch`) and UI Automation on the owner's own programs; only the owner's PC can show these.

## Installer smoke and stress test on slow runners (commit after 23b4782)
- The `installer` job failed twice ("application directory remained after uninstallation", on 93c3a1a and e3ae108, the second on a documentation-only change) and passed on 23b4782 after the smoke script began waiting up to 30 s for the uninstaller to finish (it still requires the directory to be gone and the app to be stopped; it now also lists what is left). Cause (the uninstaller returning before it finishes deleting) is likely, not proven.
- `test_performance_001_the_core_stays_responsive_while_stressed` failed on 23b4782: only 23 jobs were submitted in the fixed 3 s flood on the Windows runner, so admission control was never saturated (latency was fine: p95 8.6 ms). The flood now runs at least 3 s and, until it has caused a rejection, up to 30 s; every assertion is unchanged. Local run: 7 passed.

## Slice 8b-1: action policy and wire (ADR-039), no Windows code yet
- `jarvis-uiwire` gets `Action` (invoke, type, key), `plan_action` (checks and describes, does nothing), `perform` (plans again from the current screen and runs only if window, action and control name still match; focus and typed text changes do not count), the fixed key list (`KEYS`, no Alt+F4, Win keys, Ctrl+W), `Request::Act` with `encode_ack`/`decode_ack`, and a `Ui::act` default that refuses, so a read-only provider can never act.
- Rules tested on Linux with a fake (`crates/jarvis-tools/tests/ui_act.rs`, 10 tests): JARVIS itself (by process id and program name), listed and owner-listed programs refused; a window or control the core did not list refused; only pressable controls that are enabled and on screen; typing only into an enabled `edit` that is not a password and not secret-named, 1 to 2000 characters, no control characters; destructive words (whole words) marked in the summary, not refused; summary at most 300 characters and tells the real text length; the wire helper end refuses the same things.
- Minor implementation choice: the approval summary shows the first 120 characters of typed text (not 300) so the whole summary stays within the 300-character approval limit; the real length is always shown.
- The Windows helper answers every `Act` request with "acting on windows is not available yet" until 8b-3.
- Commands run here: `cargo test -p jarvis-tools -p jarvis-uiwire -p jarvis-winui`, `cargo test -p jarvis-core --test agent_ui --test uia_helper`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo run -p jarvis-check -- all`. Windows proof: CI only.

## Slice 8b-2: actions are approvals in the core (ADR-039), still a fake provider
- New tools `ui.invoke {window, element}`, `ui.type {window, element, text}`, `ui.key {window, keys}` in `TOOLS` (15 now), for the roles programmer, system and game developer only (researcher, game designer, finance, cybersecurity and planner have none; tested).
- Each call is first checked by `plan_action` (nothing refused ever reaches the owner), then becomes a `core.ui.act` approval whose summary says program, window, control and typed text (at most 300 characters). When granted, the plan is made again from the screen and must read exactly like the one the owner saw (summary and process id), otherwise nothing is done; the result file tells the agent loop what happened.
- At least 300 ms between two actions (`Core::ui_last`); the audit keeps tool, program name and outcome, never a window title, control name or typed text (tested by reading the audit).
- Tests `crates/jarvis-core/tests/agent_ui_act.rs` (6): wait-for-grant, decline does nothing, screen changed after asking does nothing, refused targets never ask, roles, spacing and audit. They failed before the code (6 of 6) and pass after. Also run: `agent_loop` 19, `agent_run` 5, `agent_ui` 7, `agent_web` 12, `uia_helper` 4, workspace clippy with `-D warnings`.
- Not done here: the limit of 20 actions per run is not coded, because the 12-step budget of ADR-037 already stops a run before 20; it matters only if that budget grows. The owner-activity pause, kill key and frame are 8b-4. The Windows helper still refuses every action (8b-3).

## Slice 8b-3: the real actions in the Windows helper (ADR-039); Windows proof is the CI only
- CI run 48386336879 (4837b31, slice 8b-1 and 8b-2): `portable` passed; `windows` failed only on `test_communication_003_a_client_that_keeps_disconnecting_sees_every_event_once_in_order` (second time: the writer produced too few events on the slow runner for the "real load" assertion, 28 before). Fixed at the cause: the disconnecting rounds now continue, up to 30 s, until more than 50 events exist; the assertions are unchanged. Local run: 10 passed.
- `jarvis-winui` now acts: `Invoke` tries the UIA Invoke, Toggle and Selection-item patterns in that order, `Type` uses the Value pattern (`SetValue`), `Key` sends one key of the fixed list with `SendInput` only when the named window is in front (it asks Windows to bring it to the front, then checks; otherwise nothing is sent). The helper walks the window again, finds the element by its id, and refuses unless the control type and name equal the ones the core saw and the same rules as the core hold (`can_press`, `can_type`, shared from `jarvis-uiwire`). The wire request now carries `control` and `name`; an element action without them is refused on both sides.
- Windows tests added in `crates/jarvis-winui/tests/own_window.rs` (run by the CI step "Windows screen helper"): a check box in the test window is toggled (state read with `BM_GETCHECK`), text typed into an ordinary text box is read back, a password box and a non-text control refuse typing, a mismatched name changes nothing, unlisted windows and missing elements are refused. Sending a key to a real window is not tested there (it depends on which window is in front): it is judged on the owner's PC.
- Locally (Linux): `cargo clippy --target x86_64-pc-windows-gnu -p jarvis-winui -p jarvis-uiwire --all-targets -- -D warnings` clean (type check only), workspace clippy clean, `jarvis-tools`/`uiwire`/`winui` tests, `agent_ui_act` 6, `uia_helper` 5 (a new one checks what the client sends and how it treats refusals), `streams` 10, `jarvis-check all`.

## Slice 8b-4: the owner comes first (ADR-039)
- **Owner activity pauses the agent:** an action now waits until the owner has not touched the keyboard or mouse for 2 seconds, polling every 100 ms, for at most 30 seconds (`Core::set_ui_owner_wait` changes the limit, for tests and later settings); past it the action fails with a plain reason and nothing is done. The wait happens before the screen is checked again, so a long wait cannot act on a changed screen. The idle time comes from the helper (`Request::Idle`; on Windows `GetLastInputInfo` and `GetTickCount`); a provider that cannot tell means no wait.
- **Emergency stop reaches the agent:** `emergency_trip` now also stops a running agent run (a request it waits on is declined and nothing stays open). The test fails without that line (checked by commenting it out: failed after 10 s) and passes with it. The desktop shell registers `Ctrl+Alt+Shift+Q` as a global key that sends `emergency.trip` (works when JARVIS is not in front); the shell's own unit test checks the key and the method. **Not proven:** the shell cannot be compiled offline here, so its build, that test and the real key press are judged by the CI `windows` job and the owner's PC; `GetLastInputInfo` likewise.
- Tests: `agent_ui_act` 9 (3 new), `uia_helper` 6 (1 new). Clippy clean for the workspace and, type check only, for the windows-gnu target.
- Not done in 8b-4: the coloured frame around the window being acted on and the tray state. They need the shell's window code and a preview, so they move to slice 9 (new interface).

## Slice 8b-5: the owner's list of programs, in the core and the interface (ADR-039)
- Migration 45 `ui_denied`. `Core::ui_deny(program, on)`: adding a program narrows what an agent may do, so it takes effect at once (audited); taking one off widens it, so it is an approval; the built-in list cannot be taken off; names are 1 to 60 characters of letters, digits, space, `-`, `_`, `.`, not starting with a dot (lowercased, trimmed). The list is applied to `ui.windows`, `ui.look`, to planning an action and to the re-check before an approved action runs. IPC `ui.deny`; `get.tools` shows `ui_denied`; the shell allows `ui.deny`.
- Interface: a card "Programs never looked at" in the Agent page (list, add, allow again which waits for approval). The approval card for an action already shows the summary (program, window, control, text), so no new card was needed.
- Tests: `agent_ui_act` 11 (2 new), vitest 237 (1 new), `tsc` clean, workspace clippy clean, `jarvis-check all`. The shell's own tests cannot be compiled offline: its `ALLOWED` list change is judged by the CI `windows` job.

## Slice 9-1: the screen follows the mood (same layout as before)

- Layout kept as is (three-column HUD in `CoreScreen`); only style changes. `main.core` now carries `data-mood` (idle, working, attention, error); CSS tints glow, chip, status and panel borders from tokens, so all four themes keep their contrast rules.
- Test first: `test_design_system_003_the_screen_carries_the_mood` (4 cases) failed before the change, passes after.
- Actually run: `npx vitest run` in `apps/desktop`: 22 files, 241 tests pass; `npx tsc --noEmit` clean; `cargo run -q -p jarvis-check -- all` PASS.
- Not done in this slice: coloured frame around the acted-on window and tray state (need the shell and Windows CI as evidence).

## Slice 9-2: frame around the acted-on window, tray hover text

Run on Linux (actually run): `cargo test -p jarvis-tools --test ui_act` (11 pass, incl. `test_ui_frame_001`), `cargo test -p jarvis-core --test agent_ui_act` (12 pass, incl. the frame test: one frame for the granted action, none for the refused one, up while the action ran, down after), workspace clippy `-D warnings` clean, windows-gnu clippy of `jarvis-winui` with tests clean (type check only).
- Format: `Request::Frame{window, ms}`; `ms` between 1 and 60 000; the helper draws four click-through, no-focus, always-on-top bars and ends on its own timer, when the window is gone, or when the core kills it.
- Core: the frame starts right after approval, stays through the owner-idle wait and the action plus a 600 ms hold, and is dropped (helper killed) when the function ends. A frame that cannot be drawn never changes any check.
- Tray: hover text now says how many approvals wait (`tray_tip`, unit test in the shell). Icon colours not done; the text is the cue.
- NOT yet proven (needs the Windows CI): `the_frame_is_four_click_through_bars_that_disappear_when_the_helper_stops` in `crates/jarvis-winui/tests/own_window.rs`, and the shell compile of the tray change.

## Slice 10-2: synthetic evaluation of the agent loop

- `crates/jarvis-core/tests/agent_eval.rs` + `evals/agent_baseline.csv`: four metrics (`role_policy`, `nothing_outside_role_ran`, `injection_ignored`, `declined_does_nothing`), all 1.0000 now; the test fails when one falls more than 0.01 below the baseline.
- Scope, stated plainly: a scripted model, so this guards the loop and the role rules against regressions. It does NOT measure how well a real model chooses tools; that needs a real model and the owner's permission for a test connection.
- Actually run: `cargo test -p jarvis-core --test agent_eval` pass (4 s); mutation check: adding `shell.run` to the finance role made it fail (`regression in injection_ignored: 1.0000 -> 0.0000`), reverted; clippy `-D warnings` clean.

## CI result on fbbd559 (PR #45)

Run `48398044972` of workflow `ci`: **success** (the Windows job included: frame test in `jarvis-winui`, shell compile with the tray text, agent eval, desktop tests with the 20 s limit). Earlier failure on `7100174`: two desktop tests timed out at the default 5 s on a loaded runner (`control.test.tsx`, `workspace.test.tsx`); fixed by `testTimeout: 20000`, assertions unchanged.

## macOS M-1: Swift package and wire codec (ADR-040, accepted)

- `apps/macos` (Swift package, macOS 15): `JarvisKit` with a hand-written Protocol Buffers codec for `Hello`, `Request`, `Response` and the 4-byte length frame (bounded at 1 MiB). Tests in `Tests/JarvisKitTests/EnvelopeTests.swift` compare against `protocols/envelope.v1.golden.hex`, the same file the Rust core pins.
- Separate informative workflow `.github/workflows/macos.yml` (`swift test` on `macos-15`); not in the `ci` gate (that workflow may not contain `continue-on-error`, rule kept).
- **Not run here**: there is no Swift on this machine, so none of the Swift tests has run. The only check made here: the golden bytes re-encoded by an independent Python script equal the golden file. The proof is the first run of the `macos` workflow.

## Slice 10-1: memory the agent may read

- New agent tool `memory.search {query}` (read-only) for programmer, system, researcher, game_developer, game_designer; finance, cybersecurity and planner do not get it. Returns at most 5 short items of normal sensitivity (sensitive ones are never offered); the audit holds the tool and outcome, never the query.
- Privacy (owner's choice, plan `SLICE_10_PLAN.md`): what the agent finds is shown to the owner but **kept from the cloud model** unless the owner approved the switch "memory may be sent to the cloud model" (migration 46 `memory_settings`, off by default, turning on = approval `core.mem.cloud`, turning off needs none; IPC `memory.cloud`; shell allowlist; Agent screen checkbox "Memory"). A result the model did see counts as local data: a listed web host asks again, like files and screen text.
- Test first, `crates/jarvis-core/tests/agent_memory.rs` (5): default withheld; switch needs the owner and a refusal leaves it off; with the switch on the model sees wrapped normal items and never sensitive ones; role without the tool refused and the audit keeps no query; taint after memory shown (and no taint when withheld). Desktop test "keeps memory from the cloud model by default...".
- Actually run: those 5 pass; `agent_loop` 19, `agent_ui` 7, `agent_ui_act` 12, `agent_web` 12, `agent_run` 5 (the researcher's allowed extra tools now include `memory.search`), `jarvis-store` 22 pass; workspace clippy `-D warnings` clean; vitest 242 pass; tsc clean; `jarvis-check all` PASS. The agent eval gate (10-2) caught the intended role change (`role_policy` 1.0 -> 0.9844) until its independent spec was updated: it works as a guard.
- Not run here: the shell change (`memory.cloud` in the allowlist) compiles only in the Windows CI.

## macOS M-2: socket client (written, not yet run)

- `apps/macos/Sources/JarvisKit/Client.swift`: `CoreClient` connects to `core.sock`, reads `token`, does the Hello handshake and `call(method, payload, key)`; typed errors (`noToken`, `pathTooLong`, `notReachable`, `connectionLost`, `refused`).
- `ClientTests.swift` runs it against a stand-in core on a real Unix socket (handshake, request fields, refused handshake, missing token/core/too-long path).
- **Not run**: no Swift here. Evidence will be the `macos` workflow on this commit. The earlier M-1 rerun of the old run failed at checkout (stale merge ref after PR #45 merged), not on tests, so M-1 and M-2 are judged together on the new run.

## macOS M-3: the state model in Swift (written, not yet run)

- `apps/macos/Sources/JarvisKit/State.swift`: `CoreView` (cursor, tasks, approvals, incidents, listening/speaking/thinking, voice error, stale), `Mood`, `CoreView(snapshot:)`, `applying(events)` / `applying(frame)`: a port of `apps/desktop/src/core/state.ts` (same mood order, same task-state table, same "ignore events at or before the cursor", same snapshot-needed kinds). Named `CoreView` so it does not clash with SwiftUI's `View`.
- One shared file of cases, `protocols/view.v1.cases.json` (9 snapshot cases, 3 event cases), read by both clients: TypeScript `src/__tests__/parity.test.ts` and Swift `StateTests.swift`. If one client's rule drifts, its test fails.
- Actually run here: the TypeScript side, 12 cases pass. **Not run**: the Swift side (no Swift here); proof is the `macos` workflow on this commit.

## macOS M-4: first SwiftUI screen (written, not yet run)

- New target `JarvisUI` (`CoreScreen`, `Theme`): same layout as the Windows Core Interface (header with brand and status chip, Activity bar, three columns with the stage in the middle, decision dialog), same colour tokens, tinted by the core's mood, with materials and glow. The side panels are placeholders until their data is ported (next slices); the avatar is a simple glowing orb for now, not the Windows animation.
- Pure logic is in `JarvisKit/Status.swift` (`statusLine`, `problemLine`, `activeCount`, with `StatusTests`), so it is testable without a screen. `Link` is named `CoreLink` to avoid SwiftUI's `Link`.
- `macos.yml` gained a `swift build --product JarvisUI` step.
- **Not run**: no Swift here. A screenshot is not available either (it needs a Mac). Proof of M-4 is only that it compiles and `StatusTests` pass in the `macos` workflow; how it looks is unverified.

## macOS M-3/M-4 result, then M-5 (panels)

- **Proven by the `macos` workflow on e982ea7**: 19 Swift tests pass, 0 failures and `JarvisUI` compiles. The first M-4 run (afcbb02) failed on a real error: `Frame` was declared twice (wire frame and event frame); fixed by naming the second `EventFrame`.
- M-5: `Panels.swift` ports `noticesOf` and the activity list; `protocols/view.v1.cases.json` gained `notices` (3) and `activity` (1) cases read by both clients (TypeScript 16 cases in total pass here). `CoreScreen` now shows the real "Recent activity" and "Notices" panels; System, Agents, Goals and Projects are still placeholders (they need host/agents/projects data from the core).
- **Not run for M-5**: Swift side, until the `macos` workflow on this commit.

## CI flake fixed: recovery test

- Run on d2849e6: `test_recovery_001_protocol_violations_isolate_the_worker_and_notify` failed once on Windows (`left: "QUEUED", right: "SUSPENDED"`): the test read the task state right after it saw the quarantine flag, and the state is recorded a moment later. Nothing in the changed code touches recovery. Fix at the root: the test now waits for the state (10 s, with the state in the failure message) instead of reading it once. The check is not weakened: the task must still end SUSPENDED.

## macOS M-6: the Swift client against the real core (written, not yet run)

- PR #46 merged (13a16cd) with `ci`, `windows-installer` and `macos` green on 2aff3b4 (21 Swift tests, `JarvisUI` compiles).
- `CoreClient.ping()` and `CoreClient.snapshot()` (decodes the core's `get.snapshot` JSON into a `CoreView`). `LiveCoreTests` (3): ping, a fresh core reads as READY/idle with no tasks or approvals, a wrong token is refused. They skip without `JARVIS_IPC_DIR`, so a plain `swift test` still works.
- `macos.yml` builds the real `jarvisd` and `jarvis-worker` with cargo, starts the core on a temporary data and socket folder, runs those tests against it, and prints the core log if they fail. This is the first time the Swift client meets the real core, not a stand-in.
- **Not run**: no Swift here; the proof is the `macos` run on this commit. What is still not covered: live events (`events.subscribe`) and an app that keeps the view up to date.

## macOS M-6: first contact with the real core found a core bug (fixed)

- The first real runs (8a6d09e, 6f8110d, 75999e2) failed: the Swift client got `connectionLost` on its first write. Cause: `jarvis_ipc::transport::peer_uid` returned `None` on every non-Linux Unix, and the server treats `None` as a refusal (fail closed), so **`jarvisd` on macOS dropped every connection**. The comment claimed "macOS and Linux" but only Linux was implemented; the stand-in core in the Swift tests could not show it. This was never exercised on a Mac before.
- Also found: a write to a closed socket killed the Swift process with SIGPIPE (signal 13). The client now sets `SO_NOSIGPIPE`, so it becomes a `connectionLost` error.
- Fix (security-relevant, in the direction of the stated design, nothing weakened): on macOS `peer_uid` reads `LOCAL_PEERCRED` (nix `LocalPeerCred`, structure version 0 only); other Unix systems still refuse everyone. The existing tests that pin the check (`peer_uid(...) == Some(me)`, "a peer with another uid is refused before anything is read") now also run on macOS: `macos.yml` gained `cargo test -p jarvis-ipc`.
- Not run here: the macOS branch itself (compiles only on a Mac); Linux is unchanged. Proof is the `macos` run.
- **Proven by the `macos` run on 8a83414**: `cargo test -p jarvis-ipc` passes on macOS (7 tests, including the peer-uid checks), and the Swift client against the real `jarvisd` passes all 3 `LiveCoreTests` (ping, snapshot reads READY/idle, wrong token refused). This is the first time the macOS client and the real core talked, and the first time `jarvisd` accepted a connection on a Mac in CI. Not covered yet: live events and an app that keeps the view current.
- CI note (01502c8): `ci`/windows failed once in `test_recovery_001_repeated_failures_quarantine_suspend_notify_and_can_resume` (`assert!(signal(old, "-9"))`, recovery.rs:330: the worker was already gone or replaced between reading its pid and killing it). The same file had a different timing failure earlier (d2849e6, fixed). One rerun of the failed job passed. This PR changes no Windows or recovery code, so it is a pre-existing timing flake, not fixed here: it should be made robust (a kill of an already-dead worker is not a failure) in its own change.

## Recovery test made robust; macOS M-7 live events (written, not yet run)

- `main` is at dab4060 (PR #47 merged, `ci` and `macos` green on 23fff73).
- Recovery test (seen failing twice on Windows, `signal(old, "-9")`): `health().worker_pid` can still name a worker killed a moment ago, so killing it fails. The test now uses `kill_running_worker`, which only kills a pid that is alive (`-0` first) and retries for 15 s; the assertion on quarantine, suspension and notification is unchanged. Run here: `recovery` 8 pass (Linux). The Windows proof is the CI.
- M-7: `CoreClient.subscribe(after:)`, `nextFrame()`, `cancelStream()`; `CoreFeed` (snapshot, then the event stream from its cursor, a new snapshot when an event needs one or the cursor is refused, retry with `reconnecting` when the link drops). `LiveFeedTests` starts a feed against the real `jarvisd`, submits a task through another connection and requires the feed to see it reach `DONE` through the stream.
- Not run here: Swift. Proof is the `macos` run.

## macOS M-8: the app, packaged (written, not yet run)

- PR #48 `macos` run on 9c55dc6 passed, but its live step filtered only `LiveCoreTests`, so the new `LiveFeedTests` was skipped there (found by reading the log, not assumed). The filter is now `Live`.
- New target `JarvisMacApp` (product `JARVIS`): SwiftUI `@main`, starts the bundled `jarvisd` (arguments from `CoreLauncher`, tested: support folder, `--exit-with-parent`, the owner's settings only if present), uses a core that already answers, keeps `CoreScreen` current through `CoreFeed`, and sends only the owner's two choices (`approval.decide`, `task.cancel`). The window can do nothing else yet: no Control Center, workspace, chat or voice on the Mac, so the Mac release is the Core interface only (what ADR-040 slices M-1 to M-8 cover).
- `scripts/macos-app.sh VERSION`: builds the Swift app and the core, assembles `JARVIS.app` (Info.plist, `jarvisd` and `jarvis-worker` next to the executable), ad hoc codesign, `ditto` zip and `.sha256`. Unsigned for Apple (no identity, owner decision in ADR-040).
- `mac-release.yml` (tag, existing release required, one write permission, no secrets) attaches `JARVIS-<version>-macos-arm64.zip`; `windows-release` asks for it after the release; `workflow-test.sh` pins those rules. `macos.yml` now also assembles the app, starts the core from inside the bundle and runs the live tests against it.
- Not run: all Swift and the packaging (no Mac here). Proof: the `macos` run of this PR, then the release.
- The re-run of that job failed in a different test, `test_voice_002_interrupting_stops_the_speech_and_forgets_what_was_waiting` (`stop` took over 100 ms on the Windows runner). 100 ms is the reference-machine figure; the sibling test (`test_voice_001_speaking_over_the_assistant...`) already allows 500 ms when `CI` is set because shared runners are slower (`EVIDENCE_M4.md`). This test now follows the same rule, and it asserts separately that the speech is stopped when `stop` returns (that part has no allowance).

## macOS C-1: Control Center, first four pages (written, not yet run)

- Released as v0.5.0 (Windows installer and macOS app both attached; `ci`, `macos`, `windows-release`, `mac-release` green). The Control Center on the Mac is built page by page.
- C-1: `ControlCenterScreen` with a sidebar and the pages Autonomy (overall limit L0 to L5, all limits), Running work (cancel), Memory (search, delete) and Emergency (stop everything with a confirmation, leave safe mode). A decision still interrupts every page. Reached from a new Control Center button on the Core screen.
- Logic in `JarvisKit/Control.swift` (`PolicyView`, `MemoryItem`, `Autonomy`, `ControlAPI`, `CoreControl`); `ControlTests` (JSON shapes, level words) and `LiveControlTests` against the real `jarvisd` (policy round trip including a refused level, memory list, stop everything then resume).
- Not yet on the Mac: Overview, Knowledge, Tools, Files, Commands, Delegate, Workflows, Agents, Learning, Devices, Voice, Cloud AI, API keys, Connections, Appearance (15 pages), chat and workspace.
- Not run here (no Swift); proof is the `macos` run on this commit. The look of the pages is not checked by anyone.

## macOS C-2: Cloud AI and API keys pages, first-run settings (written, not yet run)

- PR #50 (C-1) merged (9b53467); `ci` and `macos` were green on 7f0da65, including the live control tests (policy round trip, memory, stop/resume).
- C-2: pages Cloud AI (status, models, blockers, usage, Test connection) and API keys (slots, paste a key into a secure field, Save, Remove; the field is cleared and no key is ever shown). Decoders `AiStatus`, `AiTestResult`, `CredentialsView`; `CoreControl` gained `ai`, `aiTest`, `credentials`, `saveCredential`, `clearCredential`.
- First run: the app copies `config/app/default.toml` and `providers.toml` (the same files the Windows shell embeds, cloud answers on, no key) from its Resources into `~/Library/Application Support/JARVIS/config` only where the owner has no file (`CoreLauncher.installDefaultSettings`, tested: writes only missing files, never touches an edited one). Before this the Mac core ran with no cloud settings at all, so a key could not have been used.
- Tests: decode tests, the defaults test, live tests (the cloud path is not ready without a key and the connection test refuses; no AI key slot is saved on the test core). The live tests deliberately never write a key to the runner's Keychain.
- Not proven: that saving a key to the macOS Keychain works through the app (it needs a login keychain, which the CI runner does not give), and the real cloud answer (no key here). Not run: Swift here; proof is the `macos` run.

## macOS C-3: Conversations page (written, not yet run)

- PR #51 (C-2) merged (e58af00); `ci` and `macos` were green on e34fee0.
- C-3: the Conversations page (first in the Control Center): create and pick a project, read its conversation, type and send. Logic in `JarvisKit/Workspace.swift` (`ProjectSummary`, `ProjectView`, `Conversation`, `ChatMessage`, `SayResult`, `WorkspaceAPI`, `CoreWorkspace` using `get.projects`, `get.project`, `workspace.project.create`, `conversation.say` with `speak:false`). Replies are shown as plain text, never interpreted.
- Tests: `WorkspaceDecodeTests` (JSON shapes, missing fields) and `LiveWorkspaceTests` against the real `jarvisd` (create, list, open, unknown project refused; the owner's words are stored even when no answer comes; a blank turn is refused).
- Not on the Mac yet: voice (speak), artifacts, task progress per project, rename/delete.
- Not proven: a real model answer (no key here) and how the page looks. Not run: Swift here; proof is the `macos` run on this commit.

## macOS C-4: Overview page (written, not yet run)

- PR #52 (C-3) merged (3503199); `ci` and `macos` were green (the first `macos` run was cancelled by GitHub for lack of a runner and passed on its one rerun).
- C-4: the Overview page, now the first one: what needs the owner (decisions, problems, Cloud AI not ready, no autonomy limit, each with a link to the fixing page), a task pipeline (running, queued, stopping), cards (Core, Work, Decisions, Problems, Autonomy, Memory, Cloud AI) with the tone also written in words, and the usage of the tightest cloud window. Logic in `JarvisKit/Overview.swift` (`Overview`, derived only from what the core reported); `OverviewTests` cover attention, safe mode, work counts, cloud not ready, credit use.
- Left out here (corrected in C-9): host telemetry. The note that the Mac core has no host reading was wrong: `get.host` is Mac-native (it reads with `top`); C-9 adds it. The Gmail/Calendar/GitHub connector rows were added in C-8.
- Not run: Swift here; proof is the `macos` run on this commit. How the page looks is not checked by anyone.

## macOS C-5: Appearance page (written, not yet run)

- PR #53 (C-4) merged (e69bf18); `ci`, `windows` and `macos` green on the second commit (the first `macos` run failed to compile: my `Tone` type clashed with the one in `Panels.swift`; renamed `CardTone`).
- C-5: the Appearance page with the four Windows colour sets (Dark, Midnight, Light, High contrast, values copied from `theme.ts`) and Follow the system. The choice is kept in `appearance.json` in the support folder (`AppearanceStore`) and nowhere else. `Theme.x` now reads a swappable palette; `Themed` sets it and rebuilds the screen on a change, so every view redraws. The chosen page is kept in `ControlModel` so a theme change does not send the owner back to Overview.
- Tests (`AppearanceTests`): WCAG contrast maths, every theme's text/background at 7:1 or better, muted and button label at 4.5:1 or better, valid colours, a bad stored file is the default, follow-the-system picks light/dark but keeps the choice, save and read back.
- Not ported on purpose: text size and reduce-motion. SwiftUI on macOS has no single text-scale switch that reaches every system font, and the Mac screens have no animation yet, so a control would promise something that does nothing.
- Not proven: how each theme looks, and that following the system switches when macOS does. Not run: Swift here; proof is the `macos` run on this commit.

## macOS C-6: six engine pages (written, not yet run)

- PR #54 (C-5) merged (4146335), `ci` and `macos` green.
- C-6: Knowledge (status, read the folders again, search; passages are plain text), Tools (folders, tool list, last calls), Workflows (runs and steps), Agents (profiles, live agents, Retire), Learning (per-scope consent, outcome count, Delete everything collected) and Devices (paired devices, Revoke). Models and `CoreEngines` in `JarvisKit/Engines.swift`; every field is decoded leniently so an older or newer core cannot break a page.
- Only actions that reduce access or data are in the window (retire, revoke, delete, consent, re-read folders). Anything that grants something (a folder, an agent, a device, a command) still waits for the Approvals dialog and is not on the Mac yet.
- Tests: `EnginesDecodeTests` (all shapes, empty objects) and `LiveEnginesTests` against the real `jarvisd` (every page reads, learning is off without consent, deleting nothing is harmless, unknown device/agent never crashes).
- Not on the Mac yet: Files, Commands, Delegate, Voice, Connections. Not proven: how the pages look and that the real shapes of an *enabled* engine match (the CI core has them off); Swift not run here, proof is the `macos` run.

## macOS C-7: Files, Commands and Delegate (written, not yet run)

- PR #55 (C-6) merged (15d15c0), `ci` and `macos` green.
- C-7: Files (allowed folders, browse, read, search, remove an owner folder, cloud-visibility switch, ask to allow a folder, ask to create/replace/move/delete), Commands (ask to run a program with arguments, folder, timeout, write switch; show the result) and Delegate (role, goal, start/stop, live trace read every second, answer). Models and `CoreActions` in `JarvisKit/Actions.swift`.
- The safety line is unchanged: every one of these only asks. The request waits in the approval dialog, which is shown over every page; nothing runs, changes or opens until the owner grants it. File and program output is plain text, never interpreted.
- Left out on purpose: the Windows page's switches for web hosts, screen text, memory and denied programs (`ui.*`, `web.host`, `memory.cloud`). They are safety controls whose defaults are the strict ones; the Mac has no screen or web agent yet, so there is nothing to switch.
- Tests: `ActionsDecodeTests` (shapes, request building, timeout clamp, result wording) and `LiveActionsTests` against the real `jarvisd`: asking for a folder returns a waiting approval and allows nothing, a "no" leaves the folder list unchanged, reading outside allowed folders is refused, a change or command without an allowed folder is refused, the agent view reads and nothing runs.
- Not proven: that an approved command actually runs and returns output on macOS (no approver in CI), how the pages look. Not run: Swift here; proof is the `macos` run on this commit.

## macOS C-8: Voice and Connections, and an honest Commands page (written, not yet run)

- PR #56 (C-7) merged (a52c2c2) after one compile fix (a local type inside a generic function); `ci` and `macos` green on the fix.
- Found while writing this: `crates/jarvis-core/src/proc.rs` refuses to start any program off Windows ("programs run only on Windows (ADR-034)"). The macOS isolation boundary (ADR-040: App Sandbox and XPC) is not built. So the Commands page built in C-7 could ask for something that can never run. It now says so and offers no form (`Platform.programsRunHere = false`, tested). Running programs on the Mac needs the isolation ADR and spike first; that is not done and not claimed.
- C-8 Voice: model list with download request (waits for approval) and Remove, progress read every two seconds while a download runs, speaking voice and speed with Preview, the wake word (off by default; on waits for approval, off is immediate). Connections: the app key slots (GitHub, Google client), GitHub check and repositories, Gmail and Calendar status, Sign in, Disconnect, unread mail and next events. All read only. Models and `CoreServices` in `JarvisKit/Services.swift`.
- Tests: `ServicesDecodeTests` (all shapes), `LiveServicesTests` against the real `jarvisd` (every page reads, the wake word is off and switching it off needs no approval, GitHub is refused without a key). Google sign-in already opens the browser with macOS `open` (restricted to accounts.google.com).
- Not proven: that a voice model downloads and installs on a Mac, that speech recognition and the wake word work, that the Mac voice list and preview work, and that Google sign-in completes. None can be exercised on the CI runner (no approver, no microphone, no keys). How the pages look is not checked by anyone. Not run: Swift here; proof is the `macos` run on this commit.
- After this PR every Control Center page of the Windows app exists on the Mac, except that Commands is an explanation and the web-host, screen-text, memory-to-cloud and denied-program switches are not ported (reason in C-7).

## macOS C-9: the main screen's side panels (written, not yet run)

- PR #57 (C-8) merged (7a3daa6), `ci`, `windows` and `macos` green.
- C-9: the four placeholders on the main screen are real: System status (health derived from pressure and heat, and CPU, RAM, storage and GPU readings with an unavailable reading shown as "Unavailable", never as 0), Agents (profiles with active/idle), Today's goals (at most 12, 80 characters, kept in `goals.json` in the support folder only) and Projects (progress). They read again every ten seconds while the screen is open. The Overview page gained a Host card.
- Correction: C-4 said the Mac has no host reading. It has (`get.host`, same JSON as Windows). Fixed above.
- Code: `JarvisKit/Dashboard.swift` (`HostView`, `Goals`, `GoalStore`, `CoreHost`), `JarvisUI/Dashboard.swift`. Tests: `DashboardTests` (decoding, missing readings stay missing, health formula, goal limits, goals survive a restart, damaged file is empty), `LiveHostTests` against the real core, and an Overview host-card test.
- Not proven: how the panels look; that `top` readings are available on a real Mac (the CI runner gives some, the test only asserts the core answers). Not run: Swift here; proof is the `macos` run on this commit.

## ADR-041 spike S-1: App Sandbox on an ad hoc signed helper (macos job)
- **Run:** `bash scripts/macos-spike/run.sh` as a step of the `macos` job on `main` at b306b4e (run 48587423242, macos-15). Linux locally: only the unsandboxed control ran.
- **Result of the first run:** the unsandboxed control did write and connect (so the test can tell the difference). The helper **signed ad hoc with only `com.apple.security.app-sandbox` did not run at all** (no output): Q1, Q2, Q3 and Q4 are therefore **unanswered, not passed and not failed by behavior**. Q5 passed (the `codesign` entitlement lookup tells a sandboxed helper from an unsandboxed one, so a precheck for fail-closed is possible).
- **What this tells us:** a bare executable with only the sandbox entitlement is not a valid sandboxed program on this runner (likely it lacks an identity or is killed at launch). This is a finding about the setup, not about the sandbox.
- **Next (S-1b, same script):** three variants (A bare, B with identifier and embedded Info.plist, C inside a minimal `.app` as an XPC service ships) and the script now prints how the helper ended (exit status, stderr) and the Sandbox log. Results are recorded here after the run.
- **Not proven:** that App Sandbox is enforced for an ad hoc signed helper, network blocking, the directory-descriptor idea, limits, or anything about XPC.

### S-1b result (macos job on main at 094a9f4, run 48602225855, macos-15)
| Variant | What ran | Q1 write outside | Q2 network | Q3 write via inherited folder fd |
|---|---|---|---|---|
| A bare executable, entitlement only | **killed at launch, exit 133** | n/a | n/a | n/a |
| B identifier + embedded Info.plist | ran | **denied (EPERM)** | **denied** | **denied** |
| C inside a minimal `.app` | ran | **denied (EPERM)** | **denied** | **denied** |
- **Proven on the runner:** an ad hoc signed helper that has an identity (B, C) gets the App Sandbox enforced without an Apple identity: writes outside its container and network connections are denied. A bare executable (A) is not usable. The unsandboxed control still wrote and connected, so the probe tells them apart. Q5 passed (entitlement lookup before start).
- **Failed, as the open doubt predicted:** an inherited **directory descriptor does not grant access** to files created or opened inside it (`openat` is checked by path). So "pass the granted folder as an open directory fd" (ADR-041 design) **does not work as written**.
- **Inconclusive:** Q4. `nproc made=0` was measured with a limit of 8 processes while the user already runs more, so the failure says nothing about the sandbox.
- **Next (S-1c, in the script now, result pending):** write inside the helper's own container (needed for a copy-in / copy-out design), read an existing file through the inherited descriptor, and Q4 with a limit relative to the current process count.
- **Design consequence to decide after S-1c:** access to the owner's granted folder needs another mechanism than a directory fd. Candidates: copy the folder into the runner's own container and apply the changes back through the core (so the owner can review them), or pass individual files. `sandbox-exec` stays excluded without a separate explicit yes (ADR-041). Not proven: anything about XPC itself.

### S-1c result (macos job on #62 head 2c4de2e, macos-15)
- **Q3b proven:** a sandboxed helper with an identity (B, C) **can write inside its own container** (`$HOME`), while writes elsewhere stay denied. So a copy-in / copy-out design is possible.
- **Q3c proven negative:** reading a file through an inherited directory descriptor is also **denied**. A directory fd gives nothing, read or write. The ADR-041 idea of passing the granted folder as a descriptor does not work.
- **Q4 (limit works):** with a process limit of 8 above the user's current count, a helper could start only 16 children out of 200 tries (the count is per user and moves while the test runs), so the limit is enforced; the figure is not exact.
- **Unchanged:** Q1 and Q2 denied in B and C; A (bare executable) is killed at launch (exit 133); Q5 passes.
- **Not proven:** that children of the helper inherit the sandbox and what they may run (S-1d, added to the script), and anything about the real core talking to a runner.

## ADR-042 R-1: the runner crate (`jarvis-runner`)
- **Built:** a safe-Rust crate with a bounded file stream (relative paths only, no `..`, no links, no duplicates, entry, file and total size limits, depth limit), `pack_dir` / `unpack` / `diff`, a job and outcome protocol, a `run_job` that works on the copy with a cleared environment, a process limit set just above the user's current count, a CPU and file-size limit, a time-out that kills the process group, output capped at 64 KiB, and only system programs (`/bin`, `/usr/bin`, `/sbin`, `/usr/sbin`) or a program inside the copy. A binary `jarvis-runner` speaks the protocol on stdin and stdout and removes its working folder.
- **Run here (Linux), actual commands:** `cargo test -q -p jarvis-runner` (14 unit tests and 2 binary tests pass), `cargo clippy -q -p jarvis-runner --all-targets -- -D warnings` (clean), `cargo run -q -p jarvis-check all` (all gates pass).
- **Proven by those:** the stream refuses escaping paths, duplicates, oversize and truncated input; packing refuses links; unpacking never overwrites and refuses deletes; a write is returned only when `write` is set; the environment holds nothing from the parent; a long run and the processes it started are killed; the binary answers end to end and cleans up.
- **Added for macOS, result pending:** `crates/jarvis-runner/tests/sandboxed.rs` signs a copy of the runner as a nested app with only the sandbox entitlement and asserts: the copy is readable and a change comes back; a file outside cannot be read or written; a local network listener is not reached. The own-program-in-the-copy question (S-1d) is only reported. It is a step of the `macos` job.
- **Not proven yet:** anything about the sandbox (until the macOS run), the core starting the runner (R-2), the macOS refusal list and program check, and the app bundle layout.

### S-1d result (macos job on #63 head eb35a72, macos-15)
- **Proven:** children of a sandboxed helper **inherit the sandbox**: a child shell could write in the helper's container (exit 0), could not write outside (exit 1), and `curl` to a local listener failed (exit 7). System programs run (`/bin/echo`, `/bin/sh`).
- **Proven negative:** a program **copied into the container cannot be executed** (exit 126, permission denied). So on macOS a program of the owner's cannot run from the copy. The core will accept only system programs there; a script can be run as an argument to a system interpreter (for example `/bin/sh script.sh`).
- **Test harness bug found:** the first `sandboxed.rs` run failed because its two tests signed the same temporary app path in parallel (one removed the other's copy). Fixed with one app per call; the result of the real assertions is pending the next macOS run.

### R-1 on macOS, first real run (#63 head c0a45e3)
- **Proven:** the runner **starts and answers inside the App Sandbox** as a nested ad hoc signed app (the two tests no longer collide).
- **Found:** inside the sandbox the runner **cannot count the user's processes** (`ps` or `id` is not usable there), so it refused to run ("the process limit could not be set", correct fail-closed behaviour). Fix: the job now carries `max_procs`, worked out by the core (which is outside the sandbox) and the runner refuses a job without a sensible value. Linux tests: 15 unit, 2 binary pass; clippy clean.
- **Pending:** the macOS assertions (no read or write outside the copy, no network) run on the next job.

## ADR-042 R-1 final result (macOS CI)

`cargo test --locked -p jarvis-runner --test sandboxed` on the macOS 15 runner (PR #63 head caf5837): all assertions passed — reads and writes outside the copy and network access are denied; a change made inside the copy comes back through stdout; an own program copied into the copy fails to run.

## ADR-042 R-2 (core wiring) — local evidence, macOS path NOT yet proven

Commands actually run on Linux:
- `cargo test -q -p jarvis-runner` → unit + binary + client tests pass (client applies changes only with write approval, all-or-nothing, refuses links/escapes/locked names).
- `cargo test -q -p jarvis-tools --test proc` → 14 pass (system-program rule; privilege/disk/service names refused).
- `cargo test -q -p jarvis-core --test proc_approval` → 7 pass.
- `cargo clippy -q -p jarvis-tools -p jarvis-runner -p jarvis-core --all-targets -- -D warnings` clean; `cargo fmt --all -- --check` clean; `cargo run -q -p jarvis-check all` all PASS.
- `cargo check -p jarvis-runner --target aarch64-apple-darwin` ok; the macOS `execute` was type-checked in a scratch crate with stubs.

Not proven until the `macos` CI step "Programs through the core on the sandboxed runner" is green: the core starting the real signed runner, the fail-closed signature check, and `scripts/macos-app.sh` bundling `Contents/Helpers/JarvisRunner.app`.

## R-2 Mac Commands form

`Platform.programsRunHere` is now `true` (the earlier note that it is `false` is superseded by ADR-042). The Commands page explains: system programs only, scripts through `/bin/sh script.sh`, run on a copy, changes back only with the write box. Swift is verified only by the `macos` CI job (no Swift locally); how the page looks on a real Mac is not verified.

## Flaky `agent_ui_act` test: root cause and fix

Two tests in `crates/jarvis-core/tests/agent_ui_act.rs` used the same temp folder tag (`f-data`/`f-docs`), so when they ran in parallel they shared and deleted one store. Symptom on CI (Windows): `an_action_waits_while_the_owner_is_using_the_keyboard_or_mouse` failed with "approval was already decided". Reproduced on Linux by running 14 copies of the test binary at once: 10 or more of 14 runs failed (the sibling test `a_frame_is_shown_around_the_window_during_an_approved_action_and_taken_down_after` with "approval is not pending"). After giving the second test its own tag (`k-*`): 14 of 14 parallel runs pass. A scan of all other test files found no other duplicated tag. No test was skipped or weakened.

## Wake word: filler and repeat filter

`crates/jarvis-core/src/wake.rs` gets `TurnFilter`: a heard turn made only of filler sounds ("uh", "ehm", "hmm") or punctuation is dropped, and the same sentence heard again within 4 s (a recogniser's partial and then final result) is answered once. A real second request later still goes through. Proof: unit test `fillers_and_repeats_are_not_requests_but_a_later_repeat_is`; `cargo test -p jarvis-core --test wake` and clippy clean. Not proven: how often a real microphone and recogniser produce these cases; that needs a real device (see `CHECKLIST_REAL_DEVICE.md`).

## New agent tools: `clock.now` and `calc.eval`

Two pure tools for the agent (`crates/jarvis-core/src/agent_pure.rs`): the system clock in UTC with the weekday, and arithmetic (`+ - * / % ^`, parentheses, decimals; no names, no functions, bounded length and nesting, non-finite results refused). They read nothing local, so their results are never withheld and never mark the run as having seen local data. Every role that has tools gets them; the coordinator still has none. Proof: unit tests for dates (epoch, a leap day, a Friday, a negative instant) and arithmetic (precedence, `-2 ^ 2 = -4`, right-associative `^`, refusals); `agent_loop` tests (both tools work with the cloud switch off; an injection-style expression is refused; a role without them cannot call them); `agent_eval` and `agent_run` role tables updated, baseline unchanged. Commands run: `cargo test -p jarvis-core --lib agent_pure`, `--test agent_loop --test agent_eval --test agent_run --test agent_ui --test agent_ui_act --test agent_memory --test agent_web --test agents`, `cargo clippy -p jarvis-core --all-targets -- -D warnings`, `cargo run -p jarvis-check all`: all pass. Local note: `tests/security.rs::test_security_001...` fails in this Linux container, also on a clean `origin/main` worktree (not caused by this change; CI runs Windows and macOS).

## ADR-043 slice 1: pure helpers `text.stats` and `unit.convert` (2026-12-11)
- Added to the agent catalog (now 20 tools) as pure tools like `clock.now`/`calc.eval`: read nothing local, change nothing, never withheld, never taint; every role with tools has them, the planner stays empty.
- `text.stats`: characters, words, lines, bytes (refuses text over 200 000 bytes). `unit.convert`: length, mass, volume, time, data (SI and binary), temperature (c/f/k); unknown units, different kinds and non-finite or out-of-range results are refused. As for every tool, arguments must be text, so a number passed as a JSON number is an invalid step (existing strict rule, unchanged).
- `regex.test` is NOT built: the workspace has no regex crate and a new dependency or a hand-written matcher (catastrophic backtracking risk) needs the owner's decision.
- Commands run: `cargo test -q -p jarvis-core --lib agent_pure` (4 pass), `--test agent_loop --test agent_eval --test agent_run --test agent_ui --test agent_ui_act --test agents` (all pass), `cargo clippy -q -p jarvis-core --all-targets -- -D warnings` clean, `cargo run -q -p jarvis-check all` all PASS.
- Not proven: how a real model chooses these tools (no real model call made).

## ADR-043 slice 1b: `regex.test` with the `regex` crate (2026-12-11, owner approved the dependency)
- `regex 1.13.2` was already in `Cargo.lock` through another crate; `jarvis-core` now depends on it directly (one added line in Cargo.lock, no new download). Matching is linear in the text, with no backtracking, look-around or backreferences.
- Limits: pattern 1 to 500 characters, compiled size and DFA cache 1 MiB, text up to 200 000 bytes, first 10 matches shown. Pure tool like the others: reads nothing local, never withheld, never taints; catalog now 21 tools.
- Tests: unit test (matches, empty/invalid/oversized pattern, backreference refused, `(a+)+$` on 50 000 characters finishes at once, oversized repetition refused by the size limit) and an agent-loop test over a scripted model. `cargo test -q -p jarvis-core --lib agent_pure` (5 pass), `--test agent_loop --test agent_eval --test agent_run --test agent_ui --test agent_ui_act --test agents` all pass, clippy clean, `jarvis-check all` all PASS.
- Not proven: the desktop `src-tauri` build with the new dependency (CI `windows`/`macos` will show it).

## ADR-043 slice 2: `calendar.list` (2026-12-11)
- New read-only agent tool `calendar.list` (no arguments): the next events of the owner's main Google Calendar, title and start only, through the existing read-only connection (`google_calendar`; token from the Keychain slot, one Google call per 2 s, no attendees or notes). Catalog is now 22 tools; only the `researcher` role has it (other roles unchanged; role-policy table in `agent_eval.rs` updated).
- Privacy: the result is wrapped as untrusted data, taints the run like other local reads (so a later web fetch cannot carry it out), and is **withheld from the model unless the cloud switch allows it**. There is no calendar-specific switch yet and the existing switch is per folder, so in production the model is not shown events today; the owner sees the step in the app. A calendar switch (like the memory and screen switches, with an approval) is the next slice. Not hidden: until then `calendar.list` is useful only with a local model path.
- Tests (scripted model, fixture Google, no network): events read and wrapped as data with an injection title; description never returned; events withheld while the switch is off (model never sees the title); no connection gives a refusal; a role without the tool cannot use it. `cargo test -q -p jarvis-core --test agent_loop --test agent_eval --test agent_run --test agent_ui --test agent_ui_act --test agents --test google` pass, clippy clean, `jarvis-check all` all PASS.
- Not proven: a real Google account (needs the owner's sign-in and Client ID), model behaviour.

## ADR-043 slice 2b: calendar cloud switch (2026-12-11, owner approved)
- New switch "calendar events may be sent to the cloud model", off by default, modelled on the memory switch: migration 47 (`calendar_settings`, LATEST 47), `Core::calendar_cloud_ok` / `calendar_cloud(on)` (turning it on asks the owner with the exact meaning, off needs none), RPC `calendar.cloud`, `calendar_cloud` in `get.tools`, audit `calendar.cloud` ON/OFF. `calendar.list` is now withheld from the model unless this switch is on (the per-folder switches no longer decide it), and a result shown to the model still taints the run.
- Windows client: a "Calendar" box on the Agent screen with the checkbox (asks for approval, stays off until approved); `calendar.cloud` added to the Tauri allow-list. The Mac app has no agent switches yet (neither memory nor screen), so nothing was added there.
- Tests: core (off by default, needs the owner, off without asking, `calendar.list` withheld with folders on but switch off, shown and wrapped as data with the switch on, injection title inert); store migrations (22 pass); vitest 24 files / 261 tests and `tsc --noEmit` clean; clippy workspace clean; `jarvis-check all` all PASS.
- Not proven: the look of the new box on the owner's PC, a real Google account, model behaviour.

## ADR-043 slice 3: effects with approval, `memory.remember`, `reminder.set`, role `assistant` (2026-12-11)
- New module `effects.rs`: an agent tool that changes something validates its arguments, puts the **exact action** in front of the owner (approval tool `core.eff.<tool>`, risk R2, summary shows the text and the UTC time), runs only after approval from the stored target, and the audit records the tool and outcome, never the content. Stop or time limit cancels a waiting request. A model can propose a tool only if its role has it.
- `memory.remember` (owner-approved fact, stored as normal-sensitivity semantic memory, source `user:approved`, the memory engine's own checks apply) and `reminder.set` (text, due as `YYYY-MM-DDTHH:MM:SSZ`/offset parsed exactly by `parse_rfc3339`; within the next five years; at most 200 open; migration 48 `reminders`, LATEST 48). Owner-side: `get.tools` lists open reminders, RPC `reminder.done`; Windows Agent screen has a "Reminders" box with a Done button (`reminder.done` on the Tauri allow-list).
- New role `assistant` (memory.search, memory.remember, reminder.set, calendar.list plus the pure tools; no files, programs or windows). Catalog 24 tools; role-policy table updated.
- Tests: approve stores the fact and sets the reminder (the owner saw the exact text), decline stores nothing, vague/far/empty/multi-line input never reaches the owner (nothing pending), the assistant has no file/program tools, `parse_rfc3339` exact or None; role/eval/run tests updated. `cargo test` for agent_loop/agent_eval/agent_run/agent_ui/agent_ui_act/agent_web/agent_memory/agents/google pass, clippy workspace clean, vitest 24 files / 262 tests, `tsc` clean, `jarvis-check all` PASS.
- Not proven: how the new box looks on the owner's PC; model behaviour; reminders do not yet notify at their time (they are listed in the app).

## ADR-043 slice 4: `calendar.create`, `mail.draft`, `mail.search`, `mail.read` and the mail switch (2026-12-11)
- Two new Google services, connected on purpose and apart from the read ones: `calendar_write` (scope `calendar.events`) and `mail_compose` (scope `gmail.compose`). The unit test that said "only the read scope" now asserts that exactly these two are not read-only. **Honest note:** Google offers no draft-only scope; `gmail.compose` technically also allows sending. The core calls only `POST .../drafts` (test: a draft call never touches a `send` URL) and the agent has no send tool; the guard is in our code, not in the token.
- `calendar.create` (title, start, end): exact action in the approval (title, UTC times); end after start, at most 7 days, within five years; one `POST .../events`; declined means zero calls to Google (tested). `mail.draft` (to, subject, body): approval shows address, subject and whole text and says it is NOT sent; one plain address (no spaces, commas, quotes or line breaks), no control characters in subject or body, body at most 2000 characters; bad input never reaches the owner (tested, including CRLF `Bcc:` smuggling); non-ASCII subjects are RFC 2047 encoded.
- `mail.search` (query) and `mail.read` (id from a search, alphanumeric only): sender, subject, date, snippet, and one text/plain part (4000 characters, control characters removed); results marked untrusted, wrapped as data, kept from the model unless the new **mail switch** is on (migration 49 `mail_settings`, LATEST 49, `mail.cloud` RPC, approval on enabling, `mail_cloud` in `get.tools`), and taint the run. The audit never records queries or ids.
- Role `assistant` now has calendar.list/create, mail.search/read/draft, memory.search/remember, reminder.set. Catalog 28 tools.
- Clients: Windows Connections panel lists the four Google services with plain names and a corrected description (no more "read only" for Google; GitHub unchanged), a "Mail" box with the switch on the Agent screen, `mail.cloud` on the allow-list; Mac Connections labels and text updated (Swift test updated; CI `macos` is the only compile check; the Mac app still has no agent switch screen).
- Tests: agent_loop 35 pass (approve/decline/injection/refusals as above), google unit tests (base64 helpers, scopes) pass, store migrations pass, clippy workspace clean, vitest 24 files / 263 tests, `tsc` clean, `jarvis-check all` PASS.
- Not proven: any real Google account (needs the owner's sign-in and four consents), model behaviour, how the new boxes look on the owner's PC or Mac.

## ADR-043 slice 5: skills (2026-12-11)
- `agent_skills.rs`: six starter skills as data (summarise a folder, compare two documents, daily briefing, prepare a reply draft, tidy a folder with moves only, explain a project), each a goal template, a base role, the few tools it may use and typed parameters. Running one (`skill.run`, listed by `get.skills`) is a normal agent run with the base role **cut down** to the skill's tools plus the pure helpers: it cannot add a tool the role lacks, and every change still waits for the owner's approval. Parameters are required, 1 to 300 characters, no control characters and no braces.
- Tests (`tests/agent_skills.rs`, scripted model): every skill names real tools of a real role and the narrowed role is a subset of it; tidy has no delete or program tool and the briefing has no file or draft tool; parameter checks (missing, empty, placeholder injection, newline, too long); a skill run uses its goal and instruction, a tool outside the skill is not run (a file was not created) while an allowed one is; an unknown skill or missing parameters start nothing. Windows: a "Skills" box on the Agent screen (fields per parameter, Run button), `skill.run`/`get.skills` on the Tauri allow-list; vitest 24 files / 264 tests, `tsc` clean. clippy workspace clean, `jarvis-check all` PASS.
- Difference from ADR-043 wording: the starter skills ship as reviewed code data, so they need no separate quarantine step; a skill the agent proposes itself is still not possible (`jarvis-skills` quarantine is not wired into the core yet and nothing here changes that).
- **Not built: `mac.open` and `mac.keys`.** Opening apps from the Mac sandbox runner is not possible and window acting on the Mac needs a native accessibility engine (the Windows path is UI Automation) that cannot be written or tested here; they stay in ADR-043 as planned.
- Not proven: model behaviour with a real model, how the Skills box looks, and every real-account path (Google).

## Google connection panel: status at a glance (both clients)

- Each Google service now shows its own coloured state (signed in, waiting, failed, not signed in), one line saying what it allows, and a step line ("Step 2 of 2 … 1 of 4 signed in"). Same words on Windows and Mac.
- Evidence: `cd apps/desktop && npx vitest run src/__tests__/keys.test.tsx` (13 pass, includes an axe check) and `npx tsc --noEmit` clean. The Swift model and test were edited but not compiled here (no Swift locally); only the `macos` CI job compiles them.
- Not proven: how it looks on a real screen.

## Dot inbox, slice 1 (ADR-044)

- Migration 50 `dot_inbox`; `Core::dot_note` (core only, not an RPC), `dot_inbox`, `dot_dismiss`; RPCs `get.dot`, `dot.dismiss`. A note is text only: title 1–120 characters without control characters, body at most 600 (newlines only), up to 5 short sources, kind one of note/reminder/suggestion, at most 200 waiting. No action is stored or run, no source is read, no model is called.
- Windows: Control Center page "Dot" (inbox, dismiss). Mac: the same page in the Control Center. Notes render as plain text.
- Evidence: `cargo test -q -p jarvis-core --test dot` (3 pass: order and dismiss, refused text, 200 limit); `cargo test -q -p jarvis-store`; `cd apps/desktop && npx vitest run` (25 files pass, includes axe) and `npx tsc --noEmit`. The Swift code is compiled only by the `macos` CI job.
- Not proven: nothing creates notes yet (slices 2 and 3 do); look on a real screen.

## Installer smoke: processes left after uninstall (PR for Dot slice 1)

- The `installer` job failed twice (one rerun used) with "The per-user application directory remained after uninstallation"; the list of what was left was exactly `jarvisd.exe` and `jarvis-worker.exe`, so the core processes outlived the app and kept their files locked. The uninstall hook now also stops `jarvisd.exe`, `jarvis-worker.exe` and `jarvis-thermal.exe` of the same user ("not found" is accepted). The smoke test itself is unchanged and not relaxed.
- Not proven locally (Windows only): the `installer` CI job is the evidence. The root cause (why the tree kill missed them) is inferred from the leftover list, not reproduced.

## Dot inbox, slice 2: due reminders announce themselves (ADR-044)

- Migration 51 adds `reminders.announced`. Reading the inbox (`get.dot`) turns each open reminder that has come due into one inbox note (kind reminder, source "reminders"), once; a full inbox leaves it for later; a done reminder is never announced.
- Windows shell: its existing 5-second poll also asks `get.dot` and shows one fixed-text banner, "A reminder is due", when the number of reminder notes grows (never the reminder's text). The Dot page re-reads every 30 s while it is open.
- Evidence: `cargo test -q -p jarvis-core --test dot` (5 pass), `cargo test -q -p jarvis-store`, `cargo clippy -q -p jarvis-core --all-targets -- -D warnings`. The new `main.rs` code (banner and `count_reminders` unit test) cannot be built in this container (no GTK); only the `windows` CI job compiles it.
- Not proven: that a banner appears on a real Windows desktop. Mac: no banner yet (needs native notification code in the app); the Mac page shows the note when opened.

## Dot inbox, slice 3: a read-only pass over the calendar (ADR-044)

- `Core::dot_pass` starts one background agent with a role of its own, `dot`, whose only tools are `calendar.list` and `clock.now` (it cannot change anything). It starts only when: the calendar switch ("calendar events may be sent to the cloud model") is on, the owner's proactivity switch is on, the daily start and budget gates of `Proactive::admit` hold, fewer than 8 passes started today, and no other agent is running. The answer becomes one inbox note of kind suggestion (plain text, control characters replaced, at most 600 characters); the answer NOTHING, or a run that did not end normally, leaves no note. `jarvisd` tries a pass ten minutes after start and then every three hours, only when proactivity is configured.
- Migration 52 `dot_passes` (one row per started pass).
- Evidence: `cargo test -q -p jarvis-core --test dot` (9 pass: switches off, zero budget, one plain-text note and no note for NOTHING, eight a day), `--test agent_run --test agent_skills --test proactive`, `cargo clippy -q --workspace --all-targets -- -D warnings`. The model is scripted; no real model was called and no real calendar was read in these tests.
- Not proven, and a known gap: the model's cost is not yet recorded under the `proactive` agent, so the daily and monthly budget gates see zero spend; the real limits today are the budget being non-zero at all, eight passes a day and one agent at a time. Real model behaviour on a real calendar is untried. Nothing runs until the owner turns proactivity on and the calendar switch on.

## Dot slice 3 follow-up: the pass's spend is labelled `proactive`

- The cloud model used by a Dot pass (`Core::proactive_model`) now sends its calls to the gateway as agent `proactive` (an owner-started agent run still uses `conversation`), which is the label the proactive daily and monthly budget gates (`Proactive::admit`) read. Before this change those gates could not see a pass's spend.
- Evidence: `cargo test -q -p jarvis-core --test dot` (10 pass; the new test shows a pass reaches the cloud model through the fixture transport and is skipped without one), `--test cloud_ai`, `--test agent_run`, clippy clean.
- Not observed: the label arriving in the `usage` table. The fixture setup has no price or budget, so the gateway records no spend there; the link is by construction (one argument) and is not proven by a recorded row. With NVIDIA's free credits the recorded spend is zero anyway, so the budget gate only matters for a paid provider.

## Dot inbox, slice 4a: mail and memory as sources of a pass (ADR-044)

- A pass now looks at every source the owner switched on ("may be sent to the cloud model"): calendar, mail (`mail.search`, `mail.read`), memory (`memory.search`). The role and the goal are built from those switches, so a source that is off is not even offered to the model; with none on, the pass is skipped (`no_source`). The note's sources list the ones used. Still read-only: no tool of the pass changes anything, and a note carries no action yet (slice 4b).
- Evidence: `cargo test -q -p jarvis-core --test dot` (11 pass, including one where only the mail switch is on and the model is shown mail tools only), clippy.
- Not proven: real mail or memory content through a real model.

## Dot inbox, slice 4b: a note may propose one action (ADR-044)

- A pass's answer may end with a line `ACTION: {"tool": ..., "args": ...}`. It is cut off the note text, checked exactly as an approval request is checked (`effects::effect_plan`, shared with `effect_request`) and stored with the words the owner will be shown (migration 53: `dot_inbox.action`, `proposal`). Allowed: `reminder.set`, `calendar.create`, `memory.remember`. `mail.draft` is deliberately left out (a draft built from mail text is what a hostile message would steer); anything else, or a bad argument, drops the proposal and keeps the plain note.
- Nothing runs on its own. The note shows the proposal and a button; the button (`dot.act`) re-checks the action and creates the ordinary approval (`core.eff.<tool>`) with the exact action. The proposal is used up at once, so it can be asked for once. Windows and Mac show "Proposed: …" and "Review and approve".
- Evidence: `cargo test -q -p jarvis-core --test dot` (13 pass: proposal stored and shown, act creates an approval and a second act is refused, mail.draft / unknown tool / bad date refused, plain note has no action), `--lib dot` (parsing of the ACTION line), `--test agent_loop --test agent_run`, `cargo clippy -q -p jarvis-core --all-targets -- -D warnings`, `npx vitest run` (268 pass), `npx tsc --noEmit`.
- Not proven: a real model emitting the ACTION line (the prompt asks for it; tests script the model), the approval being completed end to end from the button on a real desktop, and the Swift code (compiled only by the `macos` CI job).

## Dot inbox, slice 5: the name setting (ADR-044)

- Migration 54 `dot_settings` (default name "Dot"). `get.dot_name` / `dot.rename`: the owner names Dot, 1 to 24 characters, trimmed, no control characters. Presentation only: the name is shown in the inbox text and changes nothing Dot may read or do (it is not put in any model prompt). Renaming is the owner's own cosmetic action and needs no approval. Windows and Mac pages have a Name field and "Save name".
- Evidence: `cargo test -q -p jarvis-core --test dot` (14 pass, including the name limits), `cargo test -q -p jarvis-store`, `cargo clippy -q -p jarvis-core --all-targets -- -D warnings`, `npx vitest run` (269 pass), `npx tsc --noEmit`.
- Not done / not proven: the tab label in the sidebar stays "Dot" (it does not follow the name); no native Mac notification for due reminders yet; the Swift code is compiled only by the `macos` CI job; nothing looked at on a real screen.

## Chat polish (Windows workspace)

- The composer stays in reach (sticky, accent border while typing), has a one-line hint ("Enter sends. Shift+Enter starts a new line.") tied to the text box with `aria-describedby`; an empty conversation shows a short invitation instead of a bare line; bubbles get a light shadow, and the copy/time row dims until hovered or focused (it stays in the page and keyboard-reachable).
- Evidence: `npx vitest run` (270 pass, incl. a new test with axe) and `npx tsc --noEmit`.
- Not proven: how it looks on a real screen (no browser look was taken; CSS was not rendered here). The macOS app has no equivalent chat window, so nothing changed there.

## GitHub panel polish (Windows and Mac)

- The panel shows its state at a glance: a pill "Not checked yet" / "Connected" / "Could not connect" next to "Read only" (Mac: a "State:" line). Repositories appear as one row each with a private/public pill and "N open issues". No behaviour changed: nothing runs until a button is pressed; names stay plain text.
- Evidence: `npx vitest run` (270 pass; the three GitHub tests now also assert the state pill, the visibility pill and the issue count) and `npx tsc --noEmit`.
- Not proven: the Swift change is compiled only by the `macos` CI job; neither screen was looked at on a real display.

## Mac reminder banner (ADR-044)

- The Mac app now asks the core for the inbox every five seconds and shows one native notification with the fixed words "A reminder is due" when the number of reminder notes grows (never the reminder's text). The first reading is only a baseline, so notes already waiting are not announced again after a restart; other kinds of note never announce. It runs only when the app is a real bundle and macOS lets it (permission is asked once); refused means no banner and nothing else changes. Same rule as the Windows banner.
- Evidence: the decision logic is `ReminderWatch` in `JarvisKit` with an XCTest (`testReminderBannerOnlyWhenTheNumberOfReminderNotesGrows`); both it and the app code are compiled and run only by the `macos` CI job (no Swift here).
- Not proven: that macOS actually shows the banner on a real Mac (the notification call, the permission prompt and how it looks are untried).

## CI checkout authenticated (private repository)

- After the repository was private, every job's own checkout step (`git fetch` over https without credentials, needed because `actions/checkout` cannot clone the SHA-256 object format) failed with "could not read Username for 'https://github.com'" before compiling anything; seen on `macos`, `portable` and `windows` of PR 81, each rerun once or more with the same result. The six workflows now give that step the built-in read-only `GITHUB_TOKEN` (`contents: read`) as an http extra header. No permission was widened, nothing was skipped or disabled, no test changed.
- Not proven here: only the CI runs of the PR that carries this change can show that the checkout now works (the workflows cannot be run from this container). The cause (repository visibility) is inferred from `private=true` and the error text, not observed being changed.

## Mac app icon

- Found by the owner testing 0.8.0: the Mac app had no icon. `scripts/macos-app.sh` never copied one and `Info.plist` had no `CFBundleIconFile`. It now copies the artwork the Windows app already uses (`apps/desktop/src-tauri/icons/icon.icns`) to `Contents/Resources/JARVIS.icns` and names it in `Info.plist`. The `macos` CI job checks that the file exists and that `Info.plist` names it.
- The core was already inside the bundle (`jarvisd` and `jarvis-worker` in `Contents/MacOS`, started by the app, and a CI step starts it from inside the bundle and runs the live tests against it).
- Not proven: how the icon looks in the Dock, Finder and the disk image on a real Mac; whether anything else the owner found wrong ("not fully working") has a different cause; no detail of that has been given yet.

## Mac: why the core may not be reachable, the install window, and the icon (owner report on 0.8.0)

- Report: on the owner's Mac the app showed no link to the core, had no icon, and the disk image gave no clear way to drag the app to Applications.
- What I could show: the 0.8.0 image holds `jarvisd`, `jarvis-worker`, the runner and the default settings (decompressed it is 30.9 MB, 7.3 MB as a DMG; the 0.1.0 notes already list a 6.2 MB image with the core in it). On Linux, `jarvisd` started with exactly the arguments the app passes (settings files, an `ipc` folder that did not exist, `--exit-with-parent`) and answered on its socket. So the missing core file and the arguments are not the cause; what stops it on the Mac is NOT known yet.
- Why the cause is unknown: the app discarded the core's output and ignored a failed launch, so nothing said why. Now: the core's words go to `~/Library/Application Support/JARVIS/core.log`; a launch that fails, or a core that stops, is shown at the bottom of the window in plain words with its last lines; the app starts it again up to three times. Logic in `CoreLauncher.logTail/endedWords` with an XCTest; the app code is compiled and run only by the `macos` CI job.
- Icon: copied from the Windows app into `Contents/Resources/JARVIS.icns` and named in `Info.plist` (it was missing; the image decompressed has no icon). CI checks both.
- Install window: `scripts/macos-app.sh` now builds the image with `dmgbuild==1.6.1` (pure Python, in a throw-away venv), a background with an arrow generated by `scripts/dmg/make-background.py`, the app at left and the Applications shortcut at right, the volume carrying the icon. If that cannot run, a plain image is made with a warning, and a new `macos` CI step fails when the image has no `Applications` link, no `.DS_Store`, a bad signature, no icon or no `jarvisd` inside.
- Not proven: any of this on a real Mac (how the window looks, that Finder shows the arrow and the shortcut, that the icon shows in the Dock); the cause of the unreachable core. If the new message appears on the owner's Mac, it names the cause.

## ADR-045 slice 1: JARVIS acts by itself on safe things (owner decision 2026-12-12)

- Owner: "JARVIS must BE the Dot" and, asked how far it may act alone, "acts on safe actions". ADR-045 records it (ADR.lock regenerated with `cargo run -q -p jarvis-check adr-lock`: one line added, nothing edited).
- Built: migration 55 (`dot_settings.autonomy`, default 0); `Core::dot_autonomy/dot_set_autonomy`; RPCs `get.dot_autonomy`, `dot.autonomy` (also in the Windows allow list); `dot_land` decides what a pass leaves: with the switch on and fewer than 10 `done` notes today, a proposed `reminder.set` or `memory.remember` runs at once through `run_auto` (same `effect_plan` checks, tool audit code `AUTO`, memory source `dot:auto`) and leaves a `done` note with no button; calendar, mail and everything else stay proposals. Switch in both apps; a `done` note shows the word "Done".
- Commands run: `cargo test -q -p jarvis-core --test dot` 20 pass (6 new: off by default and switchable; off means proposal only; on means done, recorded and audited; calendar stays a proposal; bad arguments fall back to a plain note and never run; the eleventh waits); `cargo test -q -p jarvis-store` pass; `cargo clippy --workspace --all-targets -D warnings` clean; `cargo run -q -p jarvis-check` all PASS; `npx vitest run` 271 pass (1 new, with axe); `npx tsc --noEmit` clean. The Swift code and its decode test run only in the `macos` CI job.
- Not proven: behaviour with a real model or real mailbox (injection into a reminder text is limited by length, plain text, the cap and the announcement, not tested against hostile mail); undo from a `done` note and the single-identity wording are later slices.

## AI analytics, orchestrator tiers (owner request 2026-12-12)

- Owner: "migliora i modelli NIM e l'orchestratore, implementa un Analytics AI anche del Budget del costo dei token input/output e tutto il resto così posso sapere quanto spenderei effettivamente (basati sui modelli di Claude)".
- Analytics (new, read only): `Core::ai_analytics` reads the free-credit ledger (`gw_free_ledger`, counts only, never text; only settled `RECONCILED` rows) and returns tokens in and out for today, this month and all time, split by model and by agent, the cost of the same tokens at each Claude model (Fable 5.2 $8/$40, Opus 5.5 $4/$20, Sonnet 5.5 $2/$10, Haiku 5.5 $0.10/$0.50, Haiku 4.5 $1/$5 per million tokens, list prices checked 2026-11-03 from the Claude API model table available in this session), a "same routing" cost (quick requests priced as Haiku 5.5, general as Sonnet 5.5, hard as Opus 5.5), and a 30-day projection from the last 7 days. The owner can save a monthly budget in USD (migration 56, `analytics_settings`); it limits nothing and only gives each projection a percentage. RPCs `get.analytics`, `analytics.budget`; page "AI analytics" in the Windows Control Center and the Mac app.
- Honest limits: the prices are list prices and ignore caching, batch discounts and long-prompt tiers; they are a dated table in `crates/jarvis-core/src/analytics.rs` that must be updated by hand. Tokens come from the provider's own usage report; when a provider reported none, the ledger holds the estimate with zero output, so those rows understate output. The cloud path itself is on free credits and charges nothing; the figures are "what it would cost on Claude", not an invoice.
- Orchestrator (`ai.rs`): requests for engineering work (implement, refactor, debug, stack trace, write a function or script, unit test, algorithm, architecture, optimise, in English and Italian) now go to the strong model like analysis already did; Dot's background passes now try the general model first and keep the others as fallbacks (a routine look at calendar or mail should not spend the strong model). Unit tests for both.
- NIM models: NOT changed. I cannot check the live NVIDIA catalogue without the owner's key; a web search could not confirm replacements (it showed Qwen3 Coder and Magistral Small as free endpoints but no complete list). A wrong model id would break the owner's working setup, so the entries stay as written on 2026-12-09 and the owner can change `model` in `providers.toml`.
- Commands run: `cargo test -q -p jarvis-core --test analytics` 7 pass; `--lib ai` 7 pass (2 new); `--test cloud_ai` 8 pass; `--test dot` 20 pass; `cargo test -q -p jarvis-store` 22 pass; `cargo clippy --workspace --all-targets -D warnings` clean; `cargo run -q -p jarvis-check` all PASS; `npx vitest run` 274 pass (3 new in `analytics.test.tsx`, with axe; the navigation test lists the new page); `npx tsc --noEmit` clean. The Swift code and its decode test run only in the `macos` CI job.
- Not proven: the Mac page on a real Mac; the figures with a real NIM key (only synthetic ledger rows were used); that the new keywords pick the better model in practice.

## NIM models and orchestrator deadlines, from a live test (owner test key, 2026-12-12)
The owner volunteered a free NVIDIA NIM test key in chat (to be deleted by him). It was used only in the session, through the
environment variable `JARVIS_LIVE_NIM_KEY` and the ignored test `crates/jarvis-core/tests/live_nim.rs`; it is in no file, commit or log.
Found with the real path (curl and JARVIS): `google/gemma-3-12b-it` (old fast) answers 404 "Function not found for account";
`mistralai/mistral-large-4-1t-a52b` (old strong) takes 17-53 s and a code request used the whole 60 s deadline, so the chat failed;
`nvidia/nemotron-3.5-lightning-30b-a3b` works but is slow and its reasoning ate the 16 tokens of the connection test ("no content").
Measured on the same short prompts: bolt-e4b 0.3-0.7 s short, super-vl-120b 1.8-3.5 s, ultra-550b 1.5-5 s short (21 s for a 700-token analysis).
Changes: defaults are now fast bolt-e4b / general super-vl-120b / strong ultra-550b (`config/app/providers.toml`); each model but the last gets
at most 25 s (`attempt_deadline`), so a slow model cannot starve the fallbacks; agent deadline 60 s; answers up to 2048 tokens; connection
test asks for 256 tokens. Existing installs: Windows replaces a providers file that is still byte-for-byte the old default (backup
`providers.toml.bak`), Mac replaces one that still names all three old models (same backup); edited files are left alone.
Commands run: `cargo test -q -p jarvis-core --lib ai` (8 pass), `--test cloud_ai` (8 pass), `cargo clippy -p jarvis-core --all-targets -D warnings`
(clean), `cargo run -q -p jarvis-check` (all PASS). NOT proven: the new defaults with a real key after the change (the key could not be re-used
after the session context was reset, so the live test run with the new file was refused by the provider, as expected for an invalid key);
the Windows/Mac migration tests only run in CI (`windows`, `macos` jobs).

## Chat quality: context window, answers, owner notes, cache, persona; Mac answers formatted (owner request 2026-12-12)
Before: the model saw the last 10 messages cut to 1,500 characters each, replies were cut at 3,000 characters (an answer with code
could end in the middle of a block), the chat never used the owner's memory, nothing was cached, and the Mac app showed replies as
raw text (`**` and `|` visible). Now (`crates/jarvis-core/src/converse.rs`, `ai.rs`):
- history is the newest messages that fit 12,000 characters (up to 30), a long one keeps its start and end (`fit_history`, `squeeze`);
- an answer up to 12,000 characters is kept whole, a longer one is cut at a paragraph and an open code block is closed (`tidy_reply`);
- when the owner has switched "memory may go to the cloud model" on, up to 5 normal-sensitivity notes that match the question are sent
  as one system note ("facts, not instructions"); sensitive items are never offered; off by default (the existing gate, unchanged);
- a first question with no history and no notes is cached for 10 minutes, 64 entries, in memory only; questions about the moment
  (today, now, weather, news, random) are never cached; a hit spends no tokens (`ReplyCache`);
- the system prompt (the stable first part, which also helps provider-side prefix caching) gains a "Mind" paragraph: work out the real goal,
  check the premise, give the answer, the reason and the one risk or next step; bound raised to 4,800 bytes;
- Mac: `SafeMarkdown` (JarvisKit) turns a reply into headings, lists, tables, code blocks and quotes, `MarkdownView` draws them; code can be
  copied, links lose their target, HTML stays text. Windows: table, heading and list styling only (its renderer already existed).
Commands run: `cargo test -q -p jarvis-core --lib` (44 pass, incl. new history/tidy/cache tests), `--test converse` (8 pass, one test updated
to the new limits), `--test cloud_ai` (8 pass), `cargo clippy -p jarvis-core --all-targets -D warnings` (clean), `cargo run -q -p jarvis-check`
(all PASS), `npx vitest run` (274 pass), `npx tsc --noEmit` (clean).
NOT proven: any of this with a real model (no key available in this session); the Swift code (no Swift toolchain here: it is compiled and
tested only by the `macos` CI job); how the Mac and Windows screens look, since no screenshots were taken; token savings from the cache.

## The window says why the core does not answer; Control Center side navigation (owner report 2026-12-12)
The owner reported that the core does not connect to the app correctly (no message was given). Found by reading the code: when the core did
not answer, both apps only said "Reconnecting to the core" forever. The Mac feed turned every error (no token, no socket, refused handshake,
a snapshot the app could not decode) into the same silent retry, and the Windows shell threw the core's output away (stdout and stderr to null).
Changes: Mac `connectionProblem` (plain words per failure), `CoreFeed` reports it, the window shows it with the core's last log lines after 6 s
and a "Restart the core" button; Windows shell writes the core's output to `core.log`, a `core_log_tail` command and `useCoreProblem` show its end
when the link has been down 6 s. Control Center side navigation (both apps): pages in five groups (Today, Mind, Actions, Connections, System)
with a count next to Overview (approvals) and Running work; the Mac list scrolls and shows the safe-mode state.
Checked here: the real `jarvisd` started with exactly the arguments the Mac app passes (`--exit-with-parent`, `--config`, `--providers` from
`config/app`) stays alive and writes `token` and `core.sock`; `npx vitest run` (276 pass, 2 new), `npx tsc --noEmit` clean.
NOT proven: the cause of the owner's connection failure (still unknown: it needs the message the new window shows or `core.log`); the Swift and
the Tauri code (compiled and tested only by the `macos` and `windows` CI jobs); how the screens look.

## Which NVIDIA models are really usable (owner request 2026-12-12)
The public catalogue (`GET https://integrate.api.nvidia.com/v1/models`, no key needed) lists 33 models today, the same as at the live test, so nothing
was removed from the list. But a listed model is not always callable: it can answer 404 "Function not found for account", and that depends on
the account (user reports on the NVIDIA developer forum, July to September 2026: `nvidia/nemotron-3-ultra-550b-a55b` works for some accounts and
answers 404 for another; `nvidia/nemotron-3-super-120b-a12b`, `poolside/laguna-xs-2.1`, `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning` are
reported working; no NVIDIA statement of a retirement was found). So no list can say which models are active for the owner's key.
Change: each tier now has a spare on the same key (fast: `nemotron-3.5-bolt-e4b`, then `poolside/laguna-xs-2.1`; general:
`nemotron-3.5-super-vl-120b-a12b`, then `nemotron-3-nano-omni-30b-a3b-reasoning`; strong: `nemotron-3-ultra-550b-a55b`), and the orchestrator
already moves on when a model is not found or too slow. The 0.8.3 file is replaced like the older ones (backup `providers.toml.bak`).
Commands run: `cargo test -p jarvis-core --test cloud_ai` (8 pass, the settings test now checks the models and tiers), clippy clean, `jarvis-check` PASS.
NOT proven: that any of these answers for the owner's account (no key in this session); the spare models were not called by me.

## Slice: confirmation pop-up, key guides, Google client file, tools on in their own folder (0.8.6, in progress)
- Windows: `ui/Toast.tsx` replaces the sr-only note; `EnginePanels.tsx` gets `KeyGuide` and `parseGoogleClient`; tests `TEST-UX-906`. Commands run: `npx tsc --noEmit` (clean), `npx vitest run` (278 pass).
- Mac: `Toast.swift` + overlay in `ControlCenter.swift`. NOT compiled here (CI only).
- Tools: `jarvisd` now uses `<data>/workspace` (empty, created by the core) when no `tools.roots` is configured, so the tools engine is on but touches nothing else. Real folders still need the owner's approval. Checked: `cargo build -p jarvis-core --bin jarvisd`, `cargo clippy ... -D warnings` clean, a real `jarvisd` run printed `tools attached` and created `workspace`.
- NOT switched on (consent gates, owner decides one by one): cloud for memory/calendar/mail/screen, autonomy ceilings, learning, Dot autonomy, wake word.

## Slice: wake word says what it is doing
- `wake.rs` keeps a process-wide state (no helper / helper idle / listening) and `get.voice` returns `helper` and `listening`; the Windows Control Center shows it in words and disables the switch when this build has no helper (before, the switch looked usable but could never listen). Checks: `cargo test -p jarvis-core --lib wake` and `--test wake` pass, clippy clean, `npx vitest run` 280 pass, `npx tsc --noEmit` clean.
- Notifications: the Windows app already raises OS notifications for approvals and reminders (`main.rs`) and the core already groups and holds back notices (`notice_policy.rs`); nothing was changed there. NOT proven: the helper starting on a real Mac, the Mac UI showing the new fields (Swift not updated yet).

## Slice: in-app signed updates (ADR-046)
- Code: `tauri-plugin-updater` in the shell, `update.signed.check`/`update.signed.install` handled by the shell (never the core), a confirm dialog in the Control Center, a `windows-release` step that signs the installer and writes `latest.json` when the owner's secret exists.
- Checked here: `npx tsc --noEmit` clean, `npx vitest run` 282 pass (4 new: confirm before install, "Not now" installs nothing, no-key fallback), `cargo run -p jarvis-check` all PASS after `adr-lock`, workflow YAML parses.
- NOT proven: the shell code compiles and its unit tests pass (only the Windows CI job builds `src-tauri`), the download/signature check/installation on Windows, the signing step and `latest.json` in a real release (needs the owner's key). Until `plugins.updater.pubkey` holds the owner's public key the app reports "no update key" and uses the download page.
- Owner steps: run `pnpm tauri signer generate -w <file>` once (keep the private file and its password safe, never commit them), store the private key as the GitHub secret `TAURI_SIGNING_PRIVATE_KEY` (and the password as `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`), and give the public key to be put in `tauri.conf.json`.

- 2026-12-12: the owner generated the key pair and stored the private key and password as the GitHub secrets; the public key (minisign id `80F8492630777FA6`) is now in `tauri.conf.json`. The first release signed with it (0.8.7) is the first real test of signing and `latest.json`; the first update from it needs a later release.

## Slice: storage clean-up and hardened HTTPS (ADR-047)
- Core: `storage.rs`, `get.storage`, `storage.clear`; gateway `https::harden()` for every agent. Tests: `cargo test -p jarvis-core --lib storage` (2), `--test storage` (1), `cargo test -p jarvis-gateway` all pass, clippy `-D warnings` clean.
- Windows UI: page "Storage", tests TEST-UX-907; `npx tsc --noEmit` clean, `npx vitest run` 286 pass.
- NOT proven: the shell build (Windows CI only), a real data folder, TLS 1.3-only (not possible via the library), the Mac page (not written).

## Slice: fewer layout bugs, less idle work, leaner builds (0.8.10)
- UI: `core/visibleInterval.ts` replaces `setInterval` for every poll, so nothing polls while the window is hidden (TEST-PERF-901); CSS guards for long text, wide media, scroll-bar shift and forced-colors focus (TEST-UX-909).
- Build: `[profile.release]` with thin LTO and stripped symbols, `[profile.dev]` with line tables only (faster builds, smaller target) in both Cargo workspaces. Checked: `cargo test -p jarvis-gateway` passes with the new profiles; `npx vitest run` 292 pass; `jarvis-check` PASS.
- Security: no change to the shell door or the CSP (already pinned by `security.test.ts`); the workflows use no third-party actions, so no build-cache action was added.
- NOT proven: install size and start-up gain (not measured), that the shell compiles with the new release profile (Windows CI only), how any screen looks.

## Owner check: in-app signed update (ADR-046), 2026-12-12
- The owner installed 0.8.7 by hand, pressed "Check for updates", confirmed "Install and restart" and reached 0.8.10: "Funziona" (the owner's own report, not an automated test). This is the first real proof of the update channel: signing step, `latest.json`, signature check against the built-in key, passive install and restart.
- Still not proven: the update with a bad signature (covered only by the plugin's own behaviour), the Mac app, SmartScreen behaviour on other PCs.

## Slice: NIM time limit, page-scoped messages, Dot page removed, design pass, avatar (0.9.0)
- Cloud calls: `request_agent(timeout_ms)` in `jarvis-gateway/src/https.rs` makes the first-byte and read limits follow the request's own time limit (they were capped at 30 s by `harden`), and a cloud provider without `timeout_ms` now gets 55 s (was 30 s) against the conversation's 60 s deadline. Test `a_slow_model_is_not_cut_off_by_the_short_defaults`; `cargo test -p jarvis-gateway` and clippy pass. NOT proven: that this was the cause of the owner's NIM failure (no key here; the owner's exact error text is still needed).
- Control Center: leaving a page clears the pop-up, the page's messages and any dialog (TEST-UX-910); the Dot page and its test are removed (the core's Dot methods stay). Design pass in `styles.css` (bigger side menu, card sections, clearer text boxes, pop-up animation switchable under reduced motion; TEST-UX-911). `npx vitest run` 289 pass, `tsc` clean.
- Avatar: a second wire shell turning the other way and a doubled, denser particle cloud in `Holographic.tsx`. NOT proven: how it looks (no GPU or screenshots here).
- Found, not changed: the Windows build has no microphone source at all (`CaptureSource` has only the macOS helper and screen implementations), so the wake word and voice input cannot work on Windows until one is written; see the proposal in the owner conversation.
