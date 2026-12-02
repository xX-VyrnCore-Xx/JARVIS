# Development roadmap

**Status:** living plan, generated from the requirements registry on 2026-12-01 and then maintained by hand. The registry ([REQUIREMENTS.csv](REQUIREMENTS.csv)) is authoritative for status; this file explains order, scope and exit gates. The normative requirement REQ-ROADMAP-001 lives in [ROADMAP.md](ROADMAP.md); decisions in [ADRs](DECISIONS.md).

## Rules of delivery
- One milestone at a time (ADR-006); within a milestone, small vertical slices, each with tests and recorded evidence ([EVIDENCE.md](EVIDENCE.md) for M0, `EVIDENCE_Mn.md` after).
- A requirement is `implemented` only when its acceptance test passes and the evidence file cites its TEST ID; otherwise `partial` with the gap stated.
- A milestone closes only when `cargo run -p jarvis-check -- milestone Mn` passes and the owner accepts it. Deferred work needs an explicit scope decision.
- Stop for owner approval on changes to architecture, scope, security, public exposure or material cost. No paid APIs without authorization.

## Milestone overview

| Milestone | Name | Requirements | Implemented | Partial | State |
|---|---|---|---|---|---|
| M0 | Foundation | 18 | 18 | 0 | Complete (local gates pass; owner acceptance recorded by directive, see below) |
| M1 | System Core | 22 | 5 | 17 | **Accepted 2026-12-02** with 17 requirements carried forward ([ADR-010](../09-decisions/ADR-010.md)) |
| M2 | Cognitive Foundation | 8 | 1 | 2 | **Accepted 2026-12-02** with 6 requirements carried forward ([ADR-011](../09-decisions/ADR-011.md)); also owns 8 requirements carried from M1 (7 fulfilled: PRIVACY-001, ARCHITECTURE-001, ARCHITECTURE-002, SECURITY-003, SYSTEM-CORE-003, DATA-001, SECURITY-001) |
| M3 | Core Experience | 7 | 0 | 0 | **Accepted 2026-12-02** with 13 requirements carried (ADR-012); all 8 slices delivered, the model-dependent half waits for D1 and D4 |
| M4 | Voice & Perception | 5 | 0 | 0 | Not started |
| M5 | Operational Intelligence | 12 | 0 | 0 | Not started |
| M6 | Memory & Knowledge | 6 | 0 | 0 | Not started |
| M7 | Autonomous Intelligence | 6 | 0 | 0 | Not started |
| M8 | Complete Experience | 1 | 0 | 0 | Not started |
| M9 | Connected Ecosystem | 5 | 0 | 0 | Not started |
| M10 | Evolution & Spatial | 1 | 0 | 0 | Not started |

## M0 — Foundation: complete
All 18 requirements are `implemented` at M0 scale (mock providers, local updater, golden error-code contract); caveats are in [ADR-009](../09-decisions/ADR-009.md) and [EVIDENCE.md](EVIDENCE.md). Exit gate: `jarvis-check milestone M0` passes locally. Remote CI: GitHub Actions run 46616581664 on the M0 commit passed every step (SHA-256 checkout, `scripts/check.sh`, history secret scan, `scripts/build.sh`) on `macos-latest`. The M1 S1 commit has not been pushed, so it has no remote run yet.

## M1 — System Core: accepted (2026-12-02)

Dependency: M0 accepted. Order of slices (each is a vertical, tested increment; later slices depend on earlier ones):

| Slice | Requirements | Deliverable | Status |
|---|---|---|---|
| S1 Transport & contract | COMMUNICATION-001, -003 | `jarvis-ipc`: Unix-socket IPC, token auth, protobuf envelope, version/deadline/idempotency validation, golden wire bytes | partial: peer-uid check, streams/cancellation and Tokio integration pending |
| S2 Persistence | DATA-001, -002, -003 | `jarvis-store`: SQLite WAL, FK, busy timeout, single writer, versioned migrations with rollback/restore, rebuildable derived index | partial: DATA-002 implemented; DATA-001 lacks encrypted object storage (S7); DATA-003 uses a term index, vector library is a benchmark decision |
| S3 Events | COMMUNICATION-002 | `jarvis-store::events`: transactional outbox, per-aggregate sequence, consumer dedup (effect + marker in one transaction), bounded exponential retry, dead letters, replay | implemented (NATS adapter is a later option) |
| S4 Runtime | SYSTEM-CORE-001, -003, ARCHITECTURE-001, -002 | `jarvis-core`: Tokio supervisor, lifecycle states, worker restart with bounded backoff and crash-loop quarantine, heartbeat health checks, bounded queue and admission control, single authorization gate, IPC command surface, `jarvisd` daemon, launchd plist generator | partial: all four acceptance tests pass with a Rust stub worker; real Python/Swift workers, launchd install, CPU/RAM pressure and OS sandboxing pending |
| S5 State & recovery | SYSTEM-CORE-002, RECOVERY-001, -002 | Migration 4 (effect log, checkpoints, reconciliations, incidents, notifications); startup reconciliation; durable intent/result records; owner resolution; incident response (quarantine, suspend, redacted evidence, notification record, resume); online backup with manifest and verified restore | SYSTEM-CORE-002 implemented; RECOVERY-001/-002 partial: no human-visible notification channel yet (UI, M3), no encrypted backups (S7) |
| S6 Security enforcement | SECURITY-001, -002, -003, ARCHITECTURE-003 | `jarvis-security`: deterministic policy engine (default deny, scoped grants, expiry, context, risk classes, untrusted provenance), single-use approvals bound to canonical action hash, actor, nonce and expiry (migration 5), `run_approved` owner path, Seatbelt sandbox with self-test and fail-closed behavior, plugin SDK v1 manifest validation and capability registry; core adapters `EnginePolicy` and `SandboxedExecutor` | SECURITY-002 implemented; SECURITY-001, -003 and ARCHITECTURE-003 partial: worker process itself not yet sandboxed, no approval UI/IPC channel, plugin discovery/persistence minimal, secret-leakage and update controls are S7 |
| S7 Privacy & supply chain | PRIVACY-001, -002, SECURITY-004 | `jarvis-privacy`: four-level classification, redaction, egress policy (restricted never to cloud, history withheld, transfer metadata without payload), redacting log, Keychain key store, ChaCha20-Poly1305, connectors with revocation (migration 6); encrypted verified backups; Ed25519-signed releases with quarantine updater and rollback protection; plugin provenance; CycloneDX SBOM; dependency-lock gate; core rejects secret-bearing tasks | partial for all three: no provider-specific routing (M2), no mic/screen/folder permissions, export/delete or retention (M4+), no vulnerability-advisory scan, release signing not yet active in CI |
| S8 Performance | PERFORMANCE-001, -002 | `jarvis-host`: macOS pressure/swap/thermal/battery readers (parsers tested on real output), governor with hysteresis (NORMAL/REDUCED/PAUSED), RSS measurement; core: interactive and background priority queues (migration 7), limits per level, profile-driven thresholds; `jarvis-bench` harness plus `jarvis-check perf` budget gate and `scripts/bench.sh`; budgets in `config/profiles/macos-16gb.toml` set from measurements | partial: stress uses injected signals (real memory exhaustion not provoked), thermal and battery runs are short, TTFT is a mock-provider overhead figure, no model lifecycle (M2) |

Exit gate: `jarvis-check milestone M1` passes (each requirement implemented or carried by an accepted ADR) and the owner accepts — met on 2026-12-02.

## M1 closure (ADR-010)

M1 was accepted by the owner on 2026-12-02. All eight slices are delivered, tested and pushed with green remote CI. 5 of 22 requirements are `implemented` and 17 are `partial`; none is `planned`. The partial ones are **carried forward** by [ADR-010](../09-decisions/ADR-010.md), which names each remaining gap and its target milestone. No status was raised without evidence. The gate encodes this: `jarvis-check milestone M1` passes because every partial requirement has an accepted carry-forward, and each target milestone's gate fails until the requirements carried into it are implemented (`jarvis-check milestone M2` currently lists 8 such requirements next to the 8 planned M2 requirements).

| Target | Carried requirements |
|---|---|
| M2 | ARCHITECTURE-001, ARCHITECTURE-002, SYSTEM-CORE-003, DATA-001, SECURITY-001, SECURITY-003, PERFORMANCE-002 (PRIVACY-001 fulfilled in M2 S1) |
| M3 | SYSTEM-CORE-001, COMMUNICATION-001, COMMUNICATION-003, SECURITY-004, RECOVERY-001, PERFORMANCE-001 (ADR-010); AI-GATEWAY-004, PERFORMANCE-002, COGNITIVE-003 (ADR-011) |
| M4 | PRIVACY-002 |
| M5 | ARCHITECTURE-003 |
| M6 | DATA-003 |

Open risks that remain with the owner: launchd installation (an owner action), a release signing key for CI, and the unexplained rare worker start hiccup noted in the S8 evidence.

## M2 — Cognitive Foundation: slice plan (planned 2026-12-02, not started)

Dependency: M1 accepted (done). M2 owns 8 requirements (COGNITIVE-001..004, AI-GATEWAY-001..004, all `planned`) and receives 8 carried from M1 by [ADR-010](../09-decisions/ADR-010.md): ARCHITECTURE-001, ARCHITECTURE-002, SYSTEM-CORE-003, DATA-001, SECURITY-001, SECURITY-003, PRIVACY-001, PERFORMANCE-002. The gate `jarvis-check milestone M2` is green only when all 16 are `implemented`. Same working rules as M1: one slice at a time, tests and mutation checks first-class, evidence in `EVIDENCE_M2.md`, push and CI after every slice, mocks and recorded fixtures by default.

Order follows dependencies: the gateway is needed by identity and the pipeline; budgets by the gateway; the real worker by local models; identity and encryption by the pipeline; the pipeline by proactivity.

| Slice | Delivers | Requirements | Acceptance evidence (tests to write first) | Owner input needed |
|---|---|---|---|---|
| **S1 Gateway core** | New crate `jarvis-gateway`: adapter contract (`discover`, `estimate`, `generate` with cancellation, `health`), provider registry with modalities, tools, context, price, latency, health and evaluation scores; adapters for NVIDIA NIM, Anthropic, OpenAI, Google, Mistral, Groq, OpenRouter and a compatible-API adapter, **all against recorded synthetic HTTP fixtures, no live calls**; routing that filters by privacy, capability, availability and budget before scoring, with logged candidates and rejection reasons; timeouts, circuit breakers, bounded retry and safe fallback. Routing consumes the S7 egress policy: sensitive context stays local, and transfer records are persisted. | AI-GATEWAY-001, -002; carried PRIVACY-001 | Each adapter mocked; incompatible provider skipped; outage fails over; sensitive context never routed to cloud even with a user override; exhausted provider excluded; circuit breaker opens and half-opens; transfer record stored without payload | none (no keys, no cost) |

**S1 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: AI-GATEWAY-001 and -002 `partial`, carried PRIVACY-001 `implemented`. Remaining for the two gateway requirements: MLX and llama.cpp local adapters (S4), real budgets (S2), a real network transport and live-endpoint verification of the codecs (owner decision D2), and a measured evaluation score instead of the configured prior (M7 evaluation pipeline).

| **S2 Budget and usage** | Migration 8 (`budgets`, `reservations`, `usage`); atomic reservation before dispatch, reconciliation with provider-reported usage, budgets per period, provider, model, agent and task, concurrency caps, unknown price blocked unless a cap is configured. Default stays `cloud_enabled=false`, monthly limit 0 EUR. | AI-GATEWAY-003 | N concurrent requests can never exceed the cap (property test with threads); reservation survives a crash and is reconciled; unknown price blocks; usage reconciliation corrects an under-estimate; budget config validated | decision D2 (what limits, if you ever enable cloud) |

**S2 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: AI-GATEWAY-003 `implemented`. `jarvis-gateway::budget::SqlBudget` (migration 8: `budgets`, `price_caps`, `reservations`, `usage`) reserves the worst-case cost atomically in one SQLite transaction, reconciles with provider-reported usage and releases on failure; total (monthly), provider, model, agent and task budgets with day, month or lifetime windows and concurrency caps; unknown price blocked unless a per-request cap is configured; no budget configured means nothing may be spent.

| **S3 Real worker and process isolation** | First real Python worker (uv-locked, supervised by the existing core) replacing the Rust stub for cognition, plus a minimal supervised Swift worker; **the worker process itself runs under Seatbelt** (read-only interpreter and venv, scratch dir, no network unless the gateway grants it), CPU and memory limits, deadline enforcement end to end, config schema versioning with a tested migration and rollback. | carried ARCHITECTURE-001, ARCHITECTURE-002, SECURITY-003, SYSTEM-CORE-003 | Worker killed, hung, flooded and escape-attempt tests rerun against the Python worker; sandbox escape test against the worker process; expired deadline cancels worker work; config v1 to v2 migration and rollback on a copied fixture | decision D3 (Python dependencies) |

**S3 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: carried ARCHITECTURE-001, ARCHITECTURE-002, SECURITY-003 and SYSTEM-CORE-003 `implemented`. A Python worker (standard library only) and a Swift worker run under the existing supervisor; the worker process itself runs under Seatbelt and the core refuses to start without a profile when `[worker] sandbox = true`; memory and CPU limits are enforced by the supervisor (polled); deadlines cancel running work and expire queued work; configuration is schema v2 with tested migration and rollback. No third-party Python dependency was needed, so decision D3 is still open for later slices. Known limits: Seatbelt is deprecated, limits are polled not kernel-enforced, GPU pressure is not measured.
| **S4 Local models and lifecycle** | Local runtime adapter (MLX on Apple silicon, llama.cpp as portable fallback) behind the gateway contract; load on demand, unload when idle, **no second model load under memory pressure** (reuses `jarvis-host`), quantization chosen from measured quality and memory, local embeddings with a version stamp. Built and tested against a fake runtime first; the real model path is switched on after D1. Re-measure the profile budgets with the real worker. | AI-GATEWAY-004; carried PERFORMANCE-002 | Memory pressure blocks a second load and keeps ping latency within budget; idle unload; quantization table decided from a benchmark report; embeddings versioned and reproducible; budgets re-measured (real TTFT, worker RSS) and `jarvis-check perf` passes | **decision D1** (which model and runtime, permission to download weights) |

**S4 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: AI-GATEWAY-004 `partial`, PERFORMANCE-002 stays `partial`. `jarvis-gateway::local` has the runtime trait, a model manager (on-demand load, leases, idle unload, refusal of new loads under memory pressure, swap or low available memory, quantization chosen from a table and the memory available now), a `LocalAdapter` that fails over on memory shortage without tripping its breaker, and versioned embeddings, all tested with a fake runtime. Worker budgets were re-measured with the Python worker and pass. Not done, needs owner decision D1: MLX or llama.cpp adapters, a measured quantization table (the shipped one is synthetic), TTFT with a real model, sustained thermal and battery runs.
| **S5 Identity, self-model and data at rest** | Persistent identity profile (professional, intelligent, contextually ironic, multilingual) stored versioned in the database, routed through the gateway; self-model of capabilities, limits, resources, performance and goals that reflects disabled capabilities; **live database objects encrypted at rest** with a Keychain key, with rotation. | COGNITIVE-003; carried DATA-001 | Provider switch keeps persona; disabling a capability changes the self-model; multilingual fixtures; the database file and WAL contain no plaintext object content; key rotation re-encrypts and old key cannot read | decision D4 (review the identity wording) |

**S5 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: carried DATA-001 `implemented`, COGNITIVE-003 `partial`. Migration 9; objects and their term index are encrypted at rest with a Keychain-backed key ring, keyed hashes, blinded index terms, atomic conversion and rotation, and a WAL/file scrub; an identity profile is stored in versions with rollback; a self-model is built from live registry state and reflects disabled and failing capabilities; the persona prompt is identical for every provider. Not done: the identity wording is a draft waiting for decision D4, the persona is not yet applied by a running pipeline (S6), and task and event payloads and memories remain plaintext in the database.
| **S6 Pipeline and planning** | Perception (intent, entities, ambiguity), retrieval hook over the existing derived index, structured planner (goals, constraints, alternatives, dependencies, verification predicates), bounded replanning, verification with uncertainty; **model output is never authorization**: retrieved and generated content carries untrusted provenance into the S6 policy engine. | COGNITIVE-001, -002; carried SECURITY-001 | Ambiguous high-impact intent asks for clarification; an unsupported claim carries uncertainty; an instruction injected in a retrieved document cannot authorize an action (end to end through the core gate and sandbox); replanning stops at its bound | none |

**S6 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: carried SECURITY-001 `implemented`, COGNITIVE-002 `implemented`, COGNITIVE-001 `partial`. New crate `jarvis-cognition` (perception, retrieval as untrusted data, structured plans with bounded replanning, claim verification) and `Policy::authorize_from` in the core gate. An instruction injected into a retrieved document cannot authorize an action even when the model obeys it, end to end through the real policy engine and sandbox. Not done: multimodal perception (M4), entailment-grade verification, and driving the pipeline from the daemon.
| **S7 Proactivity runtime** | Requests, events, scheduled analysis and persistent tasks inside budgets; concise decision records (rationale, sources, tools, uncertainty, cost, never hidden reasoning); `proactive_enabled` policy default off and enforced by the core. | COGNITIVE-004 | Disabling the proactive policy starts no new autonomous task (checked under load and after restart); decisions record sources and cost; budget exhaustion stops proactive work first | none |

**S7 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Result: COGNITIVE-004 `implemented`. Migration 10; `jarvis-core::proactive` (persistent schedules and event triggers, daily start and cost limits, a monthly share, concise decision records); the policy switch is enforced by the core at submission, at dispatch and on switch-off, with configuration as a master switch; `jarvisd` ticks the scheduler and exposes `get.proactive` / `set.proactive`. Not done: an autonomous task type that runs the cognition pipeline (the scheduling and gating are proven with the stub worker).
| **S8 M2 hardening and closure** | Full regression and mutation sweep over M2, security and privacy review of the new surfaces, benchmark rerun, closure review like M1's, ADR for anything carried again. | all 16 | `jarvis-check milestone M2` passes; `scripts/check.sh`, `scripts/build.sh` and remote CI green; the remaining-gaps table updated | acceptance |

**S8 status: delivered 2026-12-02** (evidence in [EVIDENCE_M2.md](EVIDENCE_M2.md)). Full regression three times clean, benchmarks rerun and within budget with both workers, security and privacy review done (one real finding fixed: registered secrets were not screened in proactive decision records), remaining-gaps table written. [ADR-011](../09-decisions/ADR-011.md) carries the six `partial` requirements forward; the owner accepted it on 2026-12-02 and `jarvis-check milestone M2` passes.

### Decisions the owner must make (each is needed only from the slice shown)
- **D1 (blocks the real-model half of S4):** which local model and runtime (MLX or llama.cpp), and permission to download specific weights (name, source, license, size). Weights are never committed. Until then S4 runs on a fake runtime and the carried PERFORMANCE-002 cannot close.
- **D2 (S2, and any live cloud call):** whether cloud providers are ever enabled, with which monthly cap and which providers. Live calls need an owner-supplied API key stored in the Keychain and explicit authorization; this plan never spends money, and CI never calls a provider.
- **D3 (S3):** approval to add the first third-party Python dependencies to `services/cognition` (pinned and locked with uv, listed in the SBOM) and to build the Swift worker with the installed Xcode.
- **D4 (S5):** review of the identity profile wording (tone, languages, humor boundaries) before it becomes persistent.

### Risks and how the plan handles them
- **Real runtimes are heavy and hardware dependent:** the lifecycle logic and routing are built and tested on fakes and recorded fixtures first, so M2 progress does not wait on D1; only the final measurements do.
- **Sandboxing the Python worker may need broader file access than the stub:** the Seatbelt profile is derived from a traced run and kept deny-by-default; the escape tests from S6 are rerun against it.
- **Flaky timing tests:** every slice repeats its integration suite several times and uses injected clocks and probes; the S8 start-up hiccup diagnostics stay in place.
- **Scope creep from the carried items:** each carried requirement is bound to exactly one slice above, and the M2 gate lists them, so none is silently forgotten.
- **Out of scope for M2 (deferred, already assigned):** UI and Tauri (M3), voice and screen permissions (M4), tool/skill catalog and plugin execution (M5), long-term memory and knowledge graph (M6).

## M3 — Core Experience: slice plan (planned 2026-12-02, not started)

Dependency: M2 accepted ([ADR-011](../09-decisions/ADR-011.md)). M3 owns 7 requirements (UX-001..003, DESIGN-SYSTEM-001..002, AVATAR-001..002, all `planned`) and receives 9 carried ones: SYSTEM-CORE-001, COMMUNICATION-001, COMMUNICATION-003, SECURITY-004, RECOVERY-001 and PERFORMANCE-001 from [ADR-010](../09-decisions/ADR-010.md), and AI-GATEWAY-004, PERFORMANCE-002 and COGNITIVE-003 from ADR-011. `jarvis-check milestone M3` is green only when all 16 are `implemented` or an accepted ADR carries them again. Same working rules as M1 and M2: one slice at a time, tests and mutation checks first-class, evidence in `EVIDENCE_M3.md`, push and CI after every slice, synthetic fixtures only, nothing downloaded, spent or installed without the owner.

Order: the core side comes first so the UI is built on a tested contract; the UI follows from the foundation (tokens, accessibility) to the avatar to the workspace; platform and model-dependent items come last because they need owner actions.

| Slice | Delivers | Requirements | Acceptance evidence (tests to write first) | Owner input needed |
|---|---|---|---|---|
| **S1 Event streams and recoverable state** | Subscription streams over the durable events with cursors and cancellation, idempotency-key de-duplication at the API, a "state snapshot" call (tasks, approvals, incidents, proactive policy, health) so any client can rebuild its view from the core alone. | COMMUNICATION-003; UX-001 (core side) | A client that disconnects mid-task and reconnects with its cursor receives every event once, in order, with no gap and no duplicate; a replayed request with the same key does not run twice; a UI-less core completes a task and the snapshot shows it; slow consumers are bounded (backpressure, no unbounded memory) | none |

**S1 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: carried COMMUNICATION-003 `implemented`, UX-001 `partial` (core side). Migration 11 (`events.gseq`, `api_idempotency`); `events.subscribe` streams with cursors, heartbeats, cancellation and slow-consumer cut-off; `get.snapshot` read in one transaction; request de-duplication that survives restarts; authenticated connections stay open 5 minutes instead of 5 seconds.
| **S2 IPC hardening and local API** | Peer-uid check on the Unix socket, request handling moved to the Tokio runtime, and an optional loopback-only HTTP/WebSocket gateway for external clients with the same token and schema checks. | COMMUNICATION-001 | A connection from another user is refused; a malformed or oversized frame cannot stall other clients; the HTTP/WebSocket listener binds 127.0.0.1 only, is off by default, and refuses requests without the session token; fuzz-style tests on the frame parser | **D5** (a small third-party crate for the peer credential, because `unsafe` is forbidden; and whether the loopback API is wanted at all) |

**S2 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: COMMUNICATION-001 `implemented` (after decision D9, see below). Peer-uid check before any read, a cap of 64 connections, hardened frame handling tested with abusive peers, and an optional loopback-only HTTP API (`jarvisd --http-port`) with token, `Host` and `Origin` checks and Server-Sent Events for the log. The owner accepted SSE instead of WebSocket (D9) and an OpenAPI description now exists and is tested against the server; the socket server is not Tokio-based (not required by the requirement text).
| **S3 Approvals, confirmations and notifications** | Pending approvals as typed objects (target, effect, risk, expiry) with approve, deny and cancel over IPC, bound to the existing single-use approval records; an owner notification channel (OS notification and the snapshot) for incidents, reconciliations and approvals. | UX-003 (core side); RECOVERY-001 | An approval shows exactly the action hash that will run; an expired, replayed or altered approval is refused; denying or cancelling stops the task; a reconciliation or incident produces a notification that the owner can see without opening a terminal; keyboard-reachable actions are exercised in S4-S6 | none |

**S3 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: UX-003 `partial` (core side), carried RECOVERY-001 stays `partial`. Migration 12; a worker proposal that needs approval becomes a pending approval showing tool, target, risk, summary and expiry; `approval.decide grant|deny <id>` runs the stored action once through the sandbox or refuses it; `task.cancel`; macOS notifications that cannot inject script; incidents and approvals in the snapshot. Not verified by automation: a real notification banner on a desktop.
| **S4 Desktop shell and design system** | Tauri 2 app that talks to the core through the local IPC (webview has no network and a strict content security policy), React primitives, CSS design tokens, configurable themes, text scaling, reduced motion, keyboard navigation and screen-reader labels. | DESIGN-SYSTEM-001, -002; UX-001 (UI side) | Theme changes keep contrast above the threshold (computed from the tokens in a test) and keep the layout; the Core Interface has no default sidebar; automated accessibility checks pass on every primitive; closing the UI while a task runs and reopening shows the recovered status; the webview cannot reach the network | **D6** (new JavaScript dependencies: component test runner, accessibility checker, 3D libraries; Tauri build settings) and **D7** (visual identity review) |

**S4 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: DESIGN-SYSTEM-001 and -002 `partial`, UX-001 and UX-003 stay `partial`. A React front end (tokens, four themes with contrast tests, accessible primitives, the Core Interface with no sidebar, an approval dialog and activity list, a view that is only a snapshot plus a cursor-resumed stream) and a Tauri 2 shell in its own Cargo workspace whose webview has a strict CSP and exactly four core commands. D6 approved. Open: D7 (the visual identity needs your eyes), a manual VoiceOver smoke test, and running the real window against a real core.
| **S5 Core Interface and avatar** | Centered holographic avatar with Three.js and React Three Fiber, a state machine driven by typed core events (idle, listening, thinking, speaking, working, error), static fallback without GPU support, adaptive quality and frame rate from the host governor's signals, pause when hidden, reduced-motion mode. | AVATAR-001, -002 | Simulated event sequences produce exactly the expected state transitions (including illegal ones ignored); a missing WebGL capability yields the static fallback; memory or thermal pressure lowers quality in steps and recovers with hysteresis without touching the audio path; hidden window renders nothing; frame time is measured on the reference machine and recorded | none beyond D6 and D7 |

**S5 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: AVATAR-001 `implemented`, AVATAR-002 `partial`. A holographic avatar (Three.js, React Three Fiber, custom shader) driven by typed events, with a static fallback, adaptive quality from the core's host state (`get.host`), pause when hidden and reduced motion; its code has no audio access. Verified in a real WebGL pane: the levels follow the host, and the pane exposed a real bug (a torn-down canvas was read as a GPU failure) that is fixed and tested. Not done: frame-time measurement on the reference machine with the window visible.
| **S6 Workspace** | Projects, conversations, artifacts and tasks persisted (migration 11), activity timeline with progress, intermediate results, pause and cancel, safe rendering of text, Markdown, code, tables and charts, and untrusted HTML shown only in a sandboxed, script-free frame. | UX-002; UX-003 (UI side) | A project resumes after a restart with its conversation and tasks; hostile HTML, SVG, links and Markdown cannot run script or load remote content (a corpus of payloads is tested, plus the CSP); a keyboard-only run approves, denies and cancels; pause and cancel reach the worker | none |

**S6 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: UX-002 `partial`, UX-003 stays `partial`. Migration 13; projects, conversations, messages, artifacts and project tasks persisted (content as encrypted objects); progress lines, pause and resume in the core and the Python and stub workers; a Workspace screen with conversation, files and an activity timeline; safe renderers for text, Markdown, code, tables, bar and line charts and images, with HTML only ever shown as text and an attack corpus audited in the DOM. Not done: audio, video and interactive content, a stored "context" object, and a real-window run. `dompurify` was not needed.
| **S7 Platform and release** | A launchd agent installer and uninstaller (the owner runs it), advisory scan of the Rust and JavaScript dependencies in CI, a release signing step in CI that stays unsigned until the owner provides the key, a Swift adapter that reads the real thermal state, and memory and thermal stress runs. | SYSTEM-CORE-001, SECURITY-004, PERFORMANCE-001 | The generated plist is valid and loads in a throw-away user domain; the daemon restarts after a kill under launchd; a known-vulnerable fixture dependency fails the advisory gate; the signing step refuses to run without a key and never prints it; the Swift adapter's reading matches `pmset` in a test and the governor reacts to a simulated serious state | **D8** (owner actions: install the launchd agent; add the signing key as a repository secret; allow the advisory database download in CI) |
| **S8 Model-dependent closure and hardening** | With D1 and D4 answered: a real local runtime adapter behind the lifecycle manager, a measured quantization table, TTFT and memory with a real model, sustained thermal and battery runs, the persona applied by the running pipeline. Full regression, mutation sweep, security and privacy review of the new surfaces (UI, local API, notifications), benchmark rerun, closure review. | AI-GATEWAY-004, PERFORMANCE-002, COGNITIVE-003 (if D1 and D4 are answered); all | `jarvis-check milestone M3` passes, or the requirements that still wait for an owner decision are carried by a new ADR for the owner to accept; `scripts/check.sh`, `scripts/build.sh` and remote CI green; remaining-gaps table updated | **D1**, **D4** (still open from M2) |

**S7 status: delivered 2026-12-02** (evidence in [EVIDENCE_M3.md](EVIDENCE_M3.md)). Result: SYSTEM-CORE-001, SECURITY-004 and PERFORMANCE-001 stay `partial`, each with a smaller named gap. `jarvisd service print|install|uninstall|status` (refuses without `--yes`), a Swift thermal helper read by the host monitor, `jarvis-bench --stress`, an advisory scan (`jarvis-check advisories`, opt-in in CI) and a release workflow that signs only when the owner supplies the key. Owner actions still open (D8): run `scripts/launchd-smoke.sh`, add the signing secret and public-key variable, enable the advisory scan.

### M3 decisions the owner must make

- **D1 (S8):** which local model and runtime (MLX or llama.cpp) and permission to download specific weights; without it AI-GATEWAY-004 and PERFORMANCE-002 cannot be implemented and must be carried again.
- **D4 (S8):** review of `config/identity.toml`; without it COGNITIVE-003 stays `partial`.
- **D5 (S2):** a small third-party Rust crate for the peer credential of a Unix socket, and whether an optional loopback HTTP/WebSocket API is wanted. Public exposure beyond 127.0.0.1 is not planned and would need its own decision.
- **D6 (S4):** the first third-party JavaScript dependencies beyond React (a component test runner, an accessibility checker, `three` and `@react-three/fiber`, a Markdown renderer with a sanitizer), pinned in `pnpm-lock.yaml` and listed in the SBOM.
- **D7 (S4):** a review of the visual identity (palette, typography, motion) once the first screens exist; contrast and accessibility are tested, taste is not.
- **D9 (S2): decided 2026-12-02** — Server-Sent Events are accepted instead of WebSocket for the HTTP event stream; the specification text and an OpenAPI description were updated.
- **D8 (S7):** owner actions that code cannot do: running the launchd installer, supplying a signing key as a CI secret, allowing the advisory database download in CI.

### Risks and how the plan handles them

- **Three of the carried requirements cannot be finished without the owner (D1, D4, parts of D8).** The plan puts them last and says so: if the answers are not there by S8, a new ADR will propose carrying them again instead of claiming them.
- **UI testing needs a display and a GPU.** Components, the state machine and the quality governor are tested without a browser engine or with a mocked one; real rendering and frame rates are measured manually on the reference machine and recorded as such, not as CI results.
- **Webview security.** The Tauri webview gets no network, a strict content security policy and only the commands the core exposes; the corpus test in S6 guards the renderer.
- **Scope creep from the avatar.** Visual polish is not a requirement; the acceptance tests are about states, fallback and adaptation.
- **Out of scope for M3 (already assigned):** voice and screen permissions (M4), the tool and skill catalog and plugin execution (M5), long-term memory (M6).

## Later milestones (summary; scope per owning specification)

- **M2 Cognitive Foundation** — slice plan above (8 owned requirements plus 8 carried from M1).
- **M3 Core Experience** — depends on M2 accepted (done); slice plan above. Requirements: UX-001, UX-002, UX-003, DESIGN-SYSTEM-001, DESIGN-SYSTEM-002, AVATAR-001, AVATAR-002.
- **M4 Voice & Perception** — depends on M3 accepted. Requirements: VOICE-001, VOICE-002, VOICE-003, AMBIENT-ASSISTANT-001, AMBIENT-ASSISTANT-002.
- **M5 Operational Intelligence** — depends on M4 accepted. Requirements: AGENTS-001, AGENTS-002, AGENTS-003, TOOLS-SKILLS-001, TOOLS-SKILLS-002, TOOLS-SKILLS-003, WORKFLOW-001, WORKFLOW-002, WORKFLOW-003, INTEGRATIONS-001, INTEGRATIONS-002, INTEGRATIONS-003.
- **M6 Memory & Knowledge** — depends on M5 accepted. Requirements: MEMORY-001, MEMORY-002, MEMORY-003, MEMORY-004, KNOWLEDGE-001, KNOWLEDGE-002.
- **M7 Autonomous Intelligence** — depends on M6 accepted. Requirements: LEARNING-001, LEARNING-002, LEARNING-003, AUTONOMY-001, AUTONOMY-002, AUTONOMY-003.
- **M8 Complete Experience** — depends on M7 accepted. Requirements: UX-900.
- **M9 Connected Ecosystem** — depends on M8 accepted. Requirements: PLATFORMS-001, PLATFORMS-002, DEVICES-001, DEVICES-002, DEVICES-003.
- **M10 Evolution & Spatial** — depends on M9 accepted. Requirements: SPATIAL-900.

## Known risks and open decisions

- Remote CI runs can sit in the macOS queue for 10+ minutes; a superseded run (46616299489) was still queued at last check.
- Exact libraries for TTS, embeddings, vector index and wake word are benchmark decisions (REQ-TECH-STACK-002), due before M2/M4/M6.
- Benchmark budgets are calibrated to the reference laptop; CI runners differ, so `scripts/bench.sh` is run manually on the reference hardware and is not a CI gate.
- Protocol Buffers are hand-mirrored with prost derive; `protoc`-based generation can replace it if a gRPC need appears.
- Real provider adapters, budget enforcement and model lifecycle (M2) need owner authorization for any paid calls, any model download and any new Python dependency: see decisions D1-D4 in the M2 plan.
- Public repository (ADR-007): publication is irreversible; scan history before each push (`jarvis-check secrets --history`).

## Changelog

- 2026-12-02: M3 accepted by the owner via ADR-012 (13 requirements carried to M4 and M8).

- 2026-12-02: M3 slice S8 (hardening) delivered without the model-dependent half; ADR-012 proposed to carry 13 partial requirements.

- 2026-12-02: M3 slice S7 (platform and release) delivered; SYSTEM-CORE-001, SECURITY-004, PERFORMANCE-001 stay partial with named owner actions (D8).
- 2026-12-02: M3 slice S6 (workspace) delivered (migration 13); UX-002 partial, UX-003 partial.
- 2026-12-02: M3 slice S5 (Core Interface and avatar) delivered; AVATAR-001 implemented, AVATAR-002 partial (no frame-time measurement yet).
- 2026-12-02: M3 slice S4 (desktop shell and design system) delivered; D6 approved; DESIGN-SYSTEM-001/-002 partial.
- 2026-12-02: M3 slice S3 (approvals, confirmations, notifications) delivered (migration 12); UX-003 partial, RECOVERY-001 still partial.
- 2026-12-02: D9 decided (SSE is fine); OpenAPI description added; COMMUNICATION-001 implemented.
- 2026-12-02: M3 slice S2 (IPC hardening and local API) delivered; COMMUNICATION-001 later implemented once the owner accepted SSE instead of WebSocket (D9) and the OpenAPI description was added.
- 2026-12-02: M3 slice S1 (event streams and recoverable state) delivered (migration 11); COMMUNICATION-003 implemented, UX-001 partial.
- 2026-12-02: M3 slice plan written (8 slices, owner decisions D5-D8 plus D1 and D4 from M2); implementation not started.
- 2026-12-02: ADR-011 accepted by the owner; M2 accepted with six requirements carried forward (AI-GATEWAY-004, PERFORMANCE-002, COGNITIVE-003 to M3; COGNITIVE-001 to M4; AI-GATEWAY-001 and -002 to M7).
- 2026-12-02: M2 slice S8 (hardening and closure) delivered; ADR-011 proposed to carry six partial requirements forward; M2 not yet accepted.
- 2026-12-02: M2 slice S7 (proactivity runtime) delivered (migration 10); COGNITIVE-004 implemented.
- 2026-12-02: M2 slice S6 (pipeline and planning) delivered (`jarvis-cognition`); COGNITIVE-002 and SECURITY-001 implemented, COGNITIVE-001 partial.
- 2026-12-02: M2 slice S5 (identity, self-model, data at rest) delivered (migration 9); DATA-001 implemented, COGNITIVE-003 partial; identity wording awaits D4.
- 2026-12-02: M2 slice S4 (local models and lifecycle) delivered with a fake runtime; AI-GATEWAY-004 partial; worker budgets re-measured with the Python worker; real models await D1.
- 2026-12-02: M2 slice S3 (real worker and process isolation) delivered; ARCHITECTURE-001, ARCHITECTURE-002, SECURITY-003, SYSTEM-CORE-003 implemented; config schema v2.
- 2026-12-02: M2 slice S2 (budget and usage) delivered (migration 8, `jarvis-gateway::budget`); AI-GATEWAY-003 implemented.
- 2026-12-02: M2 slice S1 (gateway core) delivered: `jarvis-gateway`, `config/providers.toml`; PRIVACY-001 fulfilled; the milestone gate now accepts fulfilled carry-forwards.
- 2026-12-02: M2 slice plan written (8 slices, decisions D1-D4); implementation not started.
- 2026-12-01: M0 completed; M1 started with slice S1.
- 2026-12-02: M1 accepted by the owner; 17 partial requirements carried forward by ADR-010; RECOVERY-002 raised to `implemented` after the closure review.
- 2026-12-02: S8 performance delivered (migration 7, `jarvis-host`, `jarvis-bench`); all eight M1 slices are now delivered.
- 2026-12-01: S7 privacy and supply chain delivered (migration 6, `jarvis-privacy`).
- 2026-12-01: S6 security enforcement delivered (migration 5, `jarvis-security`).
- 2026-12-01: S5 recovery delivered (migration 4).
- 2026-12-01: S4 runtime delivered (`jarvis-core`).
- 2026-12-01: S3 events delivered (migration 3).
- 2026-12-01: S2 persistence delivered (`jarvis-store`); local commits pushed.
