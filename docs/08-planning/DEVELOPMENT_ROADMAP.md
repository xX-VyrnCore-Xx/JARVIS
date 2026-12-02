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
| M1 | System Core | 22 | 4 | 18 | All eight slices delivered; closure open |
| M2 | Cognitive Foundation | 8 | 0 | 0 | Not started |
| M3 | Core Experience | 7 | 0 | 0 | Not started |
| M4 | Voice & Perception | 5 | 0 | 0 | Not started |
| M5 | Operational Intelligence | 12 | 0 | 0 | Not started |
| M6 | Memory & Knowledge | 6 | 0 | 0 | Not started |
| M7 | Autonomous Intelligence | 6 | 0 | 0 | Not started |
| M8 | Complete Experience | 1 | 0 | 0 | Not started |
| M9 | Connected Ecosystem | 5 | 0 | 0 | Not started |
| M10 | Evolution & Spatial | 1 | 0 | 0 | Not started |

## M0 — Foundation: complete
All 18 requirements are `implemented` at M0 scale (mock providers, local updater, golden error-code contract); caveats are in [ADR-009](../09-decisions/ADR-009.md) and [EVIDENCE.md](EVIDENCE.md). Exit gate: `jarvis-check milestone M0` passes locally. Remote CI: GitHub Actions run 46616581664 on the M0 commit passed every step (SHA-256 checkout, `scripts/check.sh`, history secret scan, `scripts/build.sh`) on `macos-latest`. The M1 S1 commit has not been pushed, so it has no remote run yet.

## M1 — System Core: in progress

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

Exit gate: `jarvis-check milestone M1` passes (all 22 M1 tasks implemented with evidence) and owner accepts.

## M1 closure plan (what stands between "slices delivered" and "M1 accepted")

All eight slices are delivered, but only 4 of 22 M1 requirements are `implemented`; 18 are `partial` and each states its gap in [EVIDENCE_M1.md](EVIDENCE_M1.md). Most gaps need components that belong to later milestones, so closing M1 literally would pull M2-M4 work forward. The gaps fall into these groups:

| Group | Gaps | Natural home |
|---|---|---|
| Real workers and UI | Python and Swift workers instead of a Rust stub; Tauri UI instead of an IPC stub; launchd service installed and loaded (owner action) | M2, M3 |
| Transport | peer-uid check, streams with cancellation and cursors, Tokio-based IPC, idempotency-key dedup at the API, REST/WebSocket for external clients | M1 hardening |
| Enforcement | worker process itself sandboxed (only tools are), approval requests exposed to the owner, plugin discovery and persistence, plugins actually executed | M1 hardening, M3 |
| Privacy and data | encrypted objects at rest, vector index, provider-specific routing, microphone/screen/folder permissions, export/delete and retention | M2, M4, M6 |
| Supply chain | vulnerability-advisory scan, a release signing key in CI | owner decision |
| Performance | real memory/thermal stress, sustained thermal and battery runs (>= 10 minutes on battery), model lifecycle and TTFT with a real model | M2 |

**Owner decision needed:** either (a) accept M1 as delivered with the table above carried forward under an explicit scope ADR (as ADR-009 did for M0), or (b) keep M1 open and schedule a hardening slice for the items marked "M1 hardening". Until then `jarvis-check milestone M1` fails by design.

## Later milestones (summary; scope per owning specification)

- **M2 Cognitive Foundation** — depends on M1 accepted. Requirements: COGNITIVE-001, COGNITIVE-002, COGNITIVE-003, COGNITIVE-004, AI-GATEWAY-001, AI-GATEWAY-002, AI-GATEWAY-003, AI-GATEWAY-004.
- **M3 Core Experience** — depends on M2 accepted. Requirements: UX-001, UX-002, UX-003, DESIGN-SYSTEM-001, DESIGN-SYSTEM-002, AVATAR-001, AVATAR-002.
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
- Real provider adapters, budget enforcement and model lifecycle (M2) need owner authorization for any paid calls.
- Public repository (ADR-007): publication is irreversible; scan history before each push (`jarvis-check secrets --history`).

## Changelog

- 2026-12-01: M0 completed; M1 started with slice S1.
- 2026-12-02: S8 performance delivered (migration 7, `jarvis-host`, `jarvis-bench`); all eight M1 slices are now delivered.
- 2026-12-01: S7 privacy and supply chain delivered (migration 6, `jarvis-privacy`).
- 2026-12-01: S6 security enforcement delivered (migration 5, `jarvis-security`).
- 2026-12-01: S5 recovery delivered (migration 4).
- 2026-12-01: S4 runtime delivered (`jarvis-core`).
- 2026-12-01: S3 events delivered (migration 3).
- 2026-12-01: S2 persistence delivered (`jarvis-store`); local commits pushed.
