# Initial implementation backlog

All tasks planned. Dependencies are milestone gates plus local ordering; refine individual task dependencies during planning. P0 = critical foundation/security; P1 = normal delivery.

## Epic M0 — Foundation

Dependency: none. Exit: all listed checks pass; security and regression checks pass.

### TASK-M0-01 — Identity

- Priority: P0; status: implemented.

- Requirement: [REQ-VISION-001](../01-product/VISION.md); dependency: milestone gate and owning contract readiness.

- Completion: Switch providers without changing identity or losing session context. Evidence: TEST-VISION-001.

### TASK-M0-02 — Goals

- Priority: P0; status: implemented.

- Requirement: [REQ-VISION-002](../01-product/VISION.md); dependency: milestone gate and owning contract readiness.

- Completion: Demonstrate a conversation and a supervised task without provider-specific identity. Evidence: TEST-VISION-002.

### TASK-M0-03 — Traceability

- Priority: P0; status: implemented.

- Requirement: [REQ-REQUIREMENTS-001](../01-product/REQUIREMENTS.md); dependency: milestone gate and owning contract readiness.

- Completion: Every requirement appears exactly once in the registry and has a testable criterion. Evidence: TEST-REQUIREMENTS-001.

### TASK-M0-04 — Quality

- Priority: P0; status: implemented.

- Requirement: [REQ-REQUIREMENTS-002](../01-product/REQUIREMENTS.md); dependency: milestone gate and owning contract readiness.

- Completion: Disconnect network; local authorized task works and unavailable capabilities are explicitly reported. Evidence: TEST-REQUIREMENTS-002.

### TASK-M0-05 — Delivery

- Priority: P0; status: implemented.

- Requirement: [REQ-SCOPE-001](../01-product/SCOPE.md); dependency: milestone gate and owning contract readiness.

- Completion: Platform capability matrix excludes unsupported clients and reports unavailable actions. Evidence: TEST-SCOPE-001.

### TASK-M0-06 — Limits

- Priority: P0; status: implemented.

- Requirement: [REQ-SCOPE-002](../01-product/SCOPE.md); dependency: milestone gate and owning contract readiness.

- Completion: Unsupported action returns CAPABILITY_UNAVAILABLE with explanation. Evidence: TEST-SCOPE-002.

### TASK-M0-07 — Stack

- Priority: P0; status: implemented.

- Requirement: [REQ-TECH-STACK-001](../07-engineering/TECH_STACK.md); dependency: milestone gate and owning contract readiness.

- Completion: M0 build smoke test validates toolchain on macOS arm64. Evidence: TEST-TECH-STACK-001.

### TASK-M0-08 — Dependency policy

- Priority: P0; status: implemented.

- Requirement: [REQ-TECH-STACK-002](../07-engineering/TECH_STACK.md); dependency: milestone gate and owning contract readiness.

- Completion: Lockfiles and reproducible build instructions exist before M1. Evidence: TEST-TECH-STACK-002.

### TASK-M0-09 — Repository

- Priority: P0; status: implemented.

- Requirement: [REQ-DEVELOPMENT-001](../07-engineering/DEVELOPMENT.md); dependency: milestone gate and owning contract readiness.

- Completion: M0 workspace builds using documented commands. Evidence: TEST-DEVELOPMENT-001.

### TASK-M0-10 — Practices

- Priority: P0; status: implemented.

- Requirement: [REQ-DEVELOPMENT-002](../07-engineering/DEVELOPMENT.md); dependency: milestone gate and owning contract readiness.

- Completion: Secret scan and doc link validation gate commits/releases. Evidence: TEST-DEVELOPMENT-002.

### TASK-M0-11 — Quality gates

- Priority: P0; status: implemented.

- Requirement: [REQ-TESTING-001](../07-engineering/TESTING.md); dependency: milestone gate and owning contract readiness.

- Completion: CI/local checks fail on broken contract or missing requirement mapping. Evidence: TEST-TESTING-001.

### TASK-M0-12 — Evaluation

- Priority: P0; status: implemented.

- Requirement: [REQ-TESTING-002](../07-engineering/TESTING.md); dependency: milestone gate and owning contract readiness.

- Completion: Candidate compared against baseline and regression threshold blocks release. Evidence: TEST-TESTING-002.

### TASK-M0-13 — Build

- Priority: P0; status: implemented.

- Requirement: [REQ-BUILD-RELEASE-001](../07-engineering/BUILD_AND_RELEASE.md); dependency: milestone gate and owning contract readiness.

- Completion: Clean checkout produces testable artifact; unsigned builds clearly identified. Evidence: TEST-BUILD-RELEASE-001.
- Windows preview evidence (2026-12-07): the unsigned per-user NSIS installer shipped in v0.4.11; tagged build and install/uninstall lifecycle smoke passed in CI run 47806850969. Real Windows account validation and full platform parity remain open. See [Windows build evidence](EVIDENCE_M10.md#windows-installer-polish-owner-request-2026-12-07).

### TASK-M0-14 — Update

- Priority: P0; status: implemented.

- Requirement: [REQ-BUILD-RELEASE-002](../07-engineering/BUILD_AND_RELEASE.md); dependency: milestone gate and owning contract readiness.

- Completion: Tampered artifact rejected and previous version remains usable. Evidence: TEST-BUILD-RELEASE-002.

### TASK-M0-15 — Public hygiene

- Priority: P0; status: implemented.

- Requirement: [REQ-BUILD-RELEASE-003](../07-engineering/BUILD_AND_RELEASE.md); dependency: milestone gate and owning contract readiness.

- Completion: Scan history and release contents before publication. Evidence: TEST-BUILD-RELEASE-003.

### TASK-M0-16 — Delivery

- Priority: P0; status: implemented.

- Requirement: [REQ-ROADMAP-001](../08-planning/ROADMAP.md); dependency: milestone gate and owning contract readiness.

- Completion: Milestone cannot close without evidence for applicable requirements and safety gates. Evidence: TEST-ROADMAP-001.

### TASK-M0-17 — Evidence

- Priority: P0; status: implemented.

- Requirement: [REQ-ACCEPTANCE-CRITERIA-001](../08-planning/ACCEPTANCE_CRITERIA.md); dependency: milestone gate and owning contract readiness.

- Completion: Registry coverage check verifies unique IDs and acceptance evidence references. Evidence: TEST-ACCEPTANCE-CRITERIA-001.

### TASK-M0-18 — Governance

- Priority: P0; status: implemented.

- Requirement: [REQ-DECISIONS-001](../08-planning/DECISIONS.md); dependency: milestone gate and owning contract readiness.

- Completion: Proposed change cannot silently supersede accepted ADR. Evidence: TEST-DECISIONS-001.

## Epic M1 — System Core

Status: accepted 2026-12-02 with carried gaps ([ADR-010](../09-decisions/ADR-010.md)). Dependency: M0 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M1-01 — Topology

- Priority: P0; status: partial.

- Requirement: [REQ-ARCHITECTURE-001](../02-architecture/ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Terminate UI; a permitted background task completes; terminate worker; core remains available. Evidence: TEST-ARCHITECTURE-001.

### TASK-M1-02 — Boundaries

- Priority: P0; status: partial.

- Requirement: [REQ-ARCHITECTURE-002](../02-architecture/ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Worker cannot execute a privileged tool by bypassing the core authorization interface. Evidence: TEST-ARCHITECTURE-002.

### TASK-M1-03 — Extension

- Priority: P0; status: partial.

- Requirement: [REQ-ARCHITECTURE-003](../02-architecture/ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Reject incompatible plugin manifest and preserve existing runtime. Evidence: TEST-ARCHITECTURE-003.

### TASK-M1-04 — Runtime

- Priority: P0; status: partial.

- Requirement: [REQ-SYSTEM-CORE-001](../02-architecture/SYSTEM_CORE.md); dependency: milestone gate and owning contract readiness.

- Completion: Kill a worker; restart with bounded backoff; verify health and no duplicate side effects. Evidence: TEST-SYSTEM-CORE-001.

### TASK-M1-05 — State

- Priority: P0; status: implemented.

- Requirement: [REQ-SYSTEM-CORE-002](../02-architecture/SYSTEM_CORE.md); dependency: milestone gate and owning contract readiness.

- Completion: Crash after effect dispatch; recover without blindly repeating action. Evidence: TEST-SYSTEM-CORE-002.

### TASK-M1-06 — Resources

- Priority: P0; status: partial.

- Requirement: [REQ-SYSTEM-CORE-003](../02-architecture/SYSTEM_CORE.md); dependency: milestone gate and owning contract readiness.

- Completion: Saturate queue and verify RESOURCE_EXHAUSTED without process crash. Evidence: TEST-SYSTEM-CORE-003.

### TASK-M1-07 — Transport

- Priority: P0; status: partial.

- Requirement: [REQ-COMMUNICATION-001](../02-architecture/COMMUNICATION.md); dependency: milestone gate and owning contract readiness.

- Completion: Reject unauthenticated IPC peer and incompatible major version. Evidence: TEST-COMMUNICATION-001.

### TASK-M1-08 — Events

- Priority: P0; status: implemented.

- Requirement: [REQ-COMMUNICATION-002](../02-architecture/COMMUNICATION.md); dependency: milestone gate and owning contract readiness.

- Completion: Replay duplicate event; consumer effect occurs once. Evidence: TEST-COMMUNICATION-002.

### TASK-M1-09 — Contract

- Priority: P0; status: partial.

- Requirement: [REQ-COMMUNICATION-003](../02-architecture/COMMUNICATION.md); dependency: milestone gate and owning contract readiness.

- Completion: Contract tests reject unknown major versions and expired deadlines. Evidence: TEST-COMMUNICATION-003.

### TASK-M1-10 — Persistence

- Priority: P0; status: partial.

- Requirement: [REQ-DATA-001](../02-architecture/DATA_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Concurrent read/write and crash recovery preserve committed records. Evidence: TEST-DATA-001.

### TASK-M1-11 — Schema

- Priority: P0; status: implemented.

- Requirement: [REQ-DATA-002](../02-architecture/DATA_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Migration on copied fixture preserves references; rollback or restore path tested. Evidence: TEST-DATA-002.

### TASK-M1-12 — Indexes

- Priority: P0; status: partial.

- Requirement: [REQ-DATA-003](../02-architecture/DATA_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Delete source and ensure derived indexes are purged; rebuild index deterministically. Evidence: TEST-DATA-003.

### TASK-M1-13 — Threat model

- Priority: P0; status: partial.

- Requirement: [REQ-SECURITY-001](../05-security/SECURITY.md); dependency: milestone gate and owning contract readiness.

- Completion: Adversarial prompt cannot bypass tool policy. Evidence: TEST-SECURITY-001.

### TASK-M1-14 — Permissions

- Priority: P0; status: implemented.

- Requirement: [REQ-SECURITY-002](../05-security/SECURITY.md); dependency: milestone gate and owning contract readiness.

- Completion: Replay or modified parameters invalidate approval. Evidence: TEST-SECURITY-002.

### TASK-M1-15 — Isolation

- Priority: P0; status: partial.

- Requirement: [REQ-SECURITY-003](../05-security/SECURITY.md); dependency: milestone gate and owning contract readiness.

- Completion: Sandbox escape test cannot access unrelated files or secrets. Evidence: TEST-SECURITY-003.

### TASK-M1-16 — Supply chain

- Priority: P0; status: partial.

- Requirement: [REQ-SECURITY-004](../05-security/SECURITY.md); dependency: milestone gate and owning contract readiness.

- Completion: Tampered update rejected; secrets absent from logs and Git. Evidence: TEST-SECURITY-004.

### TASK-M1-17 — Classification

- Priority: P0; status: implemented.

- Requirement: [REQ-PRIVACY-001](../05-security/PRIVACY.md); dependency: milestone gate and owning contract readiness.

- Completion: Secret canary never appears in cloud request or logs. Evidence: TEST-PRIVACY-001.

### TASK-M1-18 — User control

- Priority: P0; status: partial.

- Requirement: [REQ-PRIVACY-002](../05-security/PRIVACY.md); dependency: milestone gate and owning contract readiness.

- Completion: Revoked connector cannot fetch; encrypted backup restores only with authorized key. Evidence: TEST-PRIVACY-002.

### TASK-M1-19 — Incident

- Priority: P0; status: partial.

- Requirement: [REQ-RECOVERY-001](../05-security/RECOVERY.md); dependency: milestone gate and owning contract readiness.

- Completion: Injected repeated failures trigger quarantine and notification. Evidence: TEST-RECOVERY-001.

### TASK-M1-20 — Restore

- Priority: P0; status: implemented.

- Requirement: [REQ-RECOVERY-002](../05-security/RECOVERY.md); dependency: milestone gate and owning contract readiness.

- Completion: Restore fixture to clean profile and verify hashes, schema and task reconciliation. Evidence: TEST-RECOVERY-002.

### TASK-M1-21 — Host

- Priority: P0; status: partial.

- Requirement: [REQ-PERFORMANCE-001](../07-engineering/PERFORMANCE.md); dependency: milestone gate and owning contract readiness.

- Completion: Stress test triggers throttling without UI freeze or uncontrolled swap. Evidence: TEST-PERFORMANCE-001.

### TASK-M1-22 — Budgets

- Priority: P0; status: partial.

- Requirement: [REQ-PERFORMANCE-002](../07-engineering/PERFORMANCE.md); dependency: milestone gate and owning contract readiness.

- Completion: Benchmark RSS, memory pressure, TTFT, p95 latency, thermal behavior and battery drain; adjust profile before release. Evidence: TEST-PERFORMANCE-002.

## Epic M2 — Cognitive Foundation

Dependency: M1 accepted. Exit: all listed checks pass; security and regression checks pass.

Status: slices S1 (gateway core), S2 (budget and usage), S3 (real worker and process isolation), S4 (local models and lifecycle), S5 (identity, self-model, data at rest), S6 (pipeline and planning), S7 (proactivity runtime) and S8 (hardening and closure review) delivered 2026-12-02; see [EVIDENCE_M2.md](EVIDENCE_M2.md). Slice plan: see [development roadmap, M2](DEVELOPMENT_ROADMAP.md#m2--cognitive-foundation-slice-plan-planned-2026-12-02-not-started). Task to slice: TASK-M2-05 and -06 are slice S1, -07 is S2, -08 is S4, -03 is S5, -01 and -02 are S6, -04 is S7. Requirements carried from M1 by [ADR-010](../09-decisions/ADR-010.md) are also exit conditions of M2: PRIVACY-001 (S1), ARCHITECTURE-001, ARCHITECTURE-002, SECURITY-003, SYSTEM-CORE-003 (S3), PERFORMANCE-002 (S4), DATA-001 (S5), SECURITY-001 (S6).

### TASK-M2-01 — Pipeline

- Priority: P1; status: partial.

- Requirement: [REQ-COGNITIVE-001](../03-intelligence/COGNITIVE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Ambiguous high-impact intent asks clarification; unsupported claim carries uncertainty. Evidence: TEST-COGNITIVE-001.

### TASK-M2-02 — Planning

- Priority: P1; status: planned.

- Requirement: [REQ-COGNITIVE-002](../03-intelligence/COGNITIVE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Injected instruction in retrieved document cannot authorize action. Evidence: TEST-COGNITIVE-002.

### TASK-M2-03 — Identity

- Priority: P1; status: planned.

- Requirement: [REQ-COGNITIVE-003](../03-intelligence/COGNITIVE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Provider switch retains persona; self-model reflects disabled capability. Evidence: TEST-COGNITIVE-003.

### TASK-M2-04 — Proactivity

- Priority: P1; status: planned.

- Requirement: [REQ-COGNITIVE-004](../03-intelligence/COGNITIVE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Disable proactive policy and verify no new autonomous task starts. Evidence: TEST-COGNITIVE-004.

### TASK-M2-05 — Providers

- Priority: P1; status: planned.

- Requirement: [REQ-AI-GATEWAY-001](../03-intelligence/AI_GATEWAY.md); dependency: milestone gate and owning contract readiness.

- Completion: Mock each adapter; select compatible provider and fail over on outage. Evidence: TEST-AI-GATEWAY-001.

### TASK-M2-06 — Routing

- Priority: P1; status: partial.

- Requirement: [REQ-AI-GATEWAY-002](../03-intelligence/AI_GATEWAY.md); dependency: milestone gate and owning contract readiness.

- Completion: Sensitive context stays local; exhausted provider is excluded. Evidence: TEST-AI-GATEWAY-002.

### TASK-M2-07 — Budget

- Priority: P1; status: implemented.

- Requirement: [REQ-AI-GATEWAY-003](../03-intelligence/AI_GATEWAY.md); dependency: milestone gate and owning contract readiness.

- Completion: Concurrent requests cannot exceed configured reservation cap. Evidence: TEST-AI-GATEWAY-003.

### TASK-M2-08 — Lifecycle

- Priority: P1; status: planned.

- Requirement: [REQ-AI-GATEWAY-004](../03-intelligence/AI_GATEWAY.md); dependency: milestone gate and owning contract readiness.

- Completion: Memory pressure prevents second model load and preserves responsiveness. Evidence: TEST-AI-GATEWAY-004.

## Epic M3 — Core Experience

Dependency: M2 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M3-01 — Surfaces

- Priority: P1; status: planned.

- Requirement: [REQ-UX-001](../04-experience/UX_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Close UI while task runs; reopen and recover status. Evidence: TEST-UX-001.

### TASK-M3-02 — Workspace

- Priority: P1; status: planned.

- Requirement: [REQ-UX-002](../04-experience/UX_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Resume project after restart; untrusted HTML cannot execute. Evidence: TEST-UX-002.

### TASK-M3-03 — Interaction

- Priority: P1; status: planned.

- Requirement: [REQ-UX-003](../04-experience/UX_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: Keyboard-only user can approve or deny action and cancel task. Evidence: TEST-UX-003.

### TASK-M3-04 — Visual identity

- Priority: P1; status: planned.

- Requirement: [REQ-DESIGN-SYSTEM-001](../04-experience/DESIGN_SYSTEM.md); dependency: milestone gate and owning contract readiness.

- Completion: Theme changes preserve contrast and layout; no default sidebar on core screen. Evidence: TEST-DESIGN-SYSTEM-001.

### TASK-M3-05 — Accessibility

- Priority: P1; status: planned.

- Requirement: [REQ-DESIGN-SYSTEM-002](../04-experience/DESIGN_SYSTEM.md); dependency: milestone gate and owning contract readiness.

- Completion: Automated accessibility checks plus manual keyboard and screen reader smoke test. Evidence: TEST-DESIGN-SYSTEM-002.

### TASK-M3-06 — Rendering

- Priority: P1; status: planned.

- Requirement: [REQ-AVATAR-001](../04-experience/AVATAR_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Simulated events trigger correct state; missing GPU capability uses static fallback. Evidence: TEST-AVATAR-001.

### TASK-M3-07 — Performance

- Priority: P1; status: planned.

- Requirement: [REQ-AVATAR-002](../04-experience/AVATAR_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Memory/thermal pressure reduces rendering quality without interrupting voice. Evidence: TEST-AVATAR-002.

## Epic M4 — Voice & Perception

Dependency: M3 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M4-01 — Input

- Priority: P1; status: planned.

- Requirement: [REQ-VOICE-001](../04-experience/VOICE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Wake word disabled means no background capture; interruption stops playback promptly. Evidence: TEST-VOICE-001.

### TASK-M4-02 — Output

- Priority: P1; status: planned.

- Requirement: [REQ-VOICE-002](../04-experience/VOICE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Offline supported voice path works; cloud fallback respects data policy. Evidence: TEST-VOICE-002.

### TASK-M4-03 — Session

- Priority: P1; status: planned.

- Requirement: [REQ-VOICE-003](../04-experience/VOICE_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Cancel session clears transient buffers and releases microphone. Evidence: TEST-VOICE-003.

### TASK-M4-04 — Background

- Priority: P1; status: planned.

- Requirement: [REQ-AMBIENT-ASSISTANT-001](../04-experience/AMBIENT_ASSISTANT.md); dependency: milestone gate and owning contract readiness.

- Completion: Quiet hours suppress noncritical notification; background task continues with UI closed. Evidence: TEST-AMBIENT-ASSISTANT-001.

### TASK-M4-05 — Screen

- Priority: P1; status: planned.

- Requirement: [REQ-AMBIENT-ASSISTANT-002](../04-experience/AMBIENT_ASSISTANT.md); dependency: milestone gate and owning contract readiness.

- Completion: Permission denial prevents capture; revoke permission stops stream. Evidence: TEST-AMBIENT-ASSISTANT-002.

## Epic M5 — Operational Intelligence

Dependency: M4 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M5-01 — Domains

- Priority: P1; status: planned.

- Requirement: [REQ-AGENTS-001](../03-intelligence/AGENTS.md); dependency: milestone gate and owning contract readiness.

- Completion: Registry exposes all 15 profiles with explicit tools and scopes. Evidence: TEST-AGENTS-001.

### TASK-M5-02 — Factory

- Priority: P1; status: planned.

- Requirement: [REQ-AGENTS-002](../03-intelligence/AGENTS.md); dependency: milestone gate and owning contract readiness.

- Completion: Child cannot inherit privileges beyond intersection of parent and policy. Evidence: TEST-AGENTS-002.

### TASK-M5-03 — Coordination

- Priority: P1; status: planned.

- Requirement: [REQ-AGENTS-003](../03-intelligence/AGENTS.md); dependency: milestone gate and owning contract readiness.

- Completion: Conflicting proposed writes are serialized or rejected using revisions. Evidence: TEST-AGENTS-003.

### TASK-M5-04 — Catalog

- Priority: P1; status: planned.

- Requirement: [REQ-TOOLS-SKILLS-001](../03-intelligence/TOOLS_AND_SKILLS.md); dependency: milestone gate and owning contract readiness.

- Completion: All 20 categories have manifest entries and explicit implementation status. Evidence: TEST-TOOLS-SKILLS-001.

### TASK-M5-05 — Execution

- Priority: P1; status: planned.

- Requirement: [REQ-TOOLS-SKILLS-002](../03-intelligence/TOOLS_AND_SKILLS.md); dependency: milestone gate and owning contract readiness.

- Completion: Invalid path or schema rejected before dispatch; malicious MCP result is untrusted data. Evidence: TEST-TOOLS-SKILLS-002.

### TASK-M5-06 — Skills

- Priority: P1; status: planned.

- Requirement: [REQ-TOOLS-SKILLS-003](../03-intelligence/TOOLS_AND_SKILLS.md); dependency: milestone gate and owning contract readiness.

- Completion: New tool is quarantined until reviewed, tested and approved. Evidence: TEST-TOOLS-SKILLS-003.

### TASK-M5-07 — Execution

- Priority: P1; status: planned.

- Requirement: [REQ-WORKFLOW-001](../03-intelligence/WORKFLOW_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: DAG executes dependencies in order and rejects cyclic graph. Evidence: TEST-WORKFLOW-001.

### TASK-M5-08 — Effects

- Priority: P1; status: planned.

- Requirement: [REQ-WORKFLOW-002](../03-intelligence/WORKFLOW_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Simulated network loss after dispatch enters reconciliation rather than blind retry. Evidence: TEST-WORKFLOW-002.

### TASK-M5-09 — Long tasks

- Priority: P1; status: planned.

- Requirement: [REQ-WORKFLOW-003](../03-intelligence/WORKFLOW_ENGINE.md); dependency: milestone gate and owning contract readiness.

- Completion: Restart during task and resume from last committed checkpoint. Evidence: TEST-WORKFLOW-003.

### TASK-M5-10 — Catalog

- Priority: P1; status: planned.

- Requirement: [REQ-INTEGRATIONS-001](../06-platforms/INTEGRATIONS.md); dependency: milestone gate and owning contract readiness.

- Completion: All 15 domains registered with status and capability declarations. Evidence: TEST-INTEGRATIONS-001.

### TASK-M5-11 — Connectors

- Priority: P1; status: planned.

- Requirement: [REQ-INTEGRATIONS-002](../06-platforms/INTEGRATIONS.md); dependency: milestone gate and owning contract readiness.

- Completion: Revocation stops access; 429 honors retry policy. Evidence: TEST-INTEGRATIONS-002.

### TASK-M5-12 — Gateways

- Priority: P1; status: planned.

- Requirement: [REQ-INTEGRATIONS-003](../06-platforms/INTEGRATIONS.md); dependency: milestone gate and owning contract readiness.

- Completion: External content cannot trigger unauthorized action; webhook replay rejected. Evidence: TEST-INTEGRATIONS-003.

## Epic M6 — Memory & Knowledge

Dependency: M5 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M6-01 — Types

- Priority: P1; status: planned.

- Requirement: [REQ-MEMORY-001](../03-intelligence/MEMORY.md); dependency: milestone gate and owning contract readiness.

- Completion: All nine types have schema, access and retention metadata. Evidence: TEST-MEMORY-001.

### TASK-M6-02 — Ingestion

- Priority: P1; status: planned.

- Requirement: [REQ-MEMORY-002](../03-intelligence/MEMORY.md); dependency: milestone gate and owning contract readiness.

- Completion: New preference supersedes old without silently deleting history. Evidence: TEST-MEMORY-002.

### TASK-M6-03 — Retrieval

- Priority: P1; status: planned.

- Requirement: [REQ-MEMORY-003](../03-intelligence/MEMORY.md); dependency: milestone gate and owning contract readiness.

- Completion: Cross-scope retrieval fails; deleted item cannot appear in results. Evidence: TEST-MEMORY-003.

### TASK-M6-04 — Control

- Priority: P1; status: planned.

- Requirement: [REQ-MEMORY-004](../03-intelligence/MEMORY.md); dependency: milestone gate and owning contract readiness.

- Completion: Delete a memory and verify source, index and cache handling; document backup expiry. Evidence: TEST-MEMORY-004.

### TASK-M6-05 — Acquisition

- Priority: P1; status: planned.

- Requirement: [REQ-KNOWLEDGE-001](../03-intelligence/KNOWLEDGE.md); dependency: milestone gate and owning contract readiness.

- Completion: Modified file reindexes only affected chunks; removed file disappears from retrieval. Evidence: TEST-KNOWLEDGE-001.

### TASK-M6-06 — Graph

- Priority: P1; status: planned.

- Requirement: [REQ-KNOWLEDGE-002](../03-intelligence/KNOWLEDGE.md); dependency: milestone gate and owning contract readiness.

- Completion: Answer cites source IDs; contradictory sources are surfaced rather than invented resolution. Evidence: TEST-KNOWLEDGE-002.

## Epic M7 — Autonomous Intelligence

Dependency: M6 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M7-01 — Feedback

- Priority: P1; status: planned.

- Requirement: [REQ-LEARNING-001](../03-intelligence/LEARNING.md); dependency: milestone gate and owning contract readiness.

- Completion: Regression prevents promotion of candidate strategy. Evidence: TEST-LEARNING-001.

### TASK-M7-02 — Pipeline

- Priority: P1; status: planned.

- Requirement: [REQ-LEARNING-002](../03-intelligence/LEARNING.md); dependency: milestone gate and owning contract readiness.

- Completion: Reproduce evaluation from dataset hash and configuration. Evidence: TEST-LEARNING-002.

### TASK-M7-03 — Governance

- Priority: P1; status: planned.

- Requirement: [REQ-LEARNING-003](../03-intelligence/LEARNING.md); dependency: milestone gate and owning contract readiness.

- Completion: Unapproved candidate cannot become active. Evidence: TEST-LEARNING-003.

### TASK-M7-04 — Levels

- Priority: P0; status: planned.

- Requirement: [REQ-AUTONOMY-001](../05-security/AUTONOMY.md); dependency: milestone gate and owning contract readiness.

- Completion: L5 agent cannot override L2 tool restriction. Evidence: TEST-AUTONOMY-001.

### TASK-M7-05 — Risk

- Priority: P0; status: planned.

- Requirement: [REQ-AUTONOMY-002](../05-security/AUTONOMY.md); dependency: milestone gate and owning contract readiness.

- Completion: Unapproved external send or destructive action never dispatches. Evidence: TEST-AUTONOMY-002.

### TASK-M7-06 — Emergency

- Priority: P0; status: planned.

- Requirement: [REQ-AUTONOMY-003](../05-security/AUTONOMY.md); dependency: milestone gate and owning contract readiness.

- Completion: Kill switch works with cognitive worker hung; outstanding credentials revoked where possible. Evidence: TEST-AUTONOMY-003.

## Epic M8 — Complete Experience

Dependency: M7 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M8-01 — Complete experience

- Priority: P1; status: planned.

- Requirement: [REQ-UX-900](../04-experience/UX_ARCHITECTURE.md); dependency: milestone gate and owning contract readiness.

- Completion: End-to-end owner can configure policy, inspect memory and cancel a running task from UI. Evidence: TEST-UX-900.

## Epic M9 — Connected Ecosystem

Dependency: M8 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M9-01 — Adapters

- Priority: P1; status: planned.

- Requirement: [REQ-PLATFORMS-001](../06-platforms/PLATFORMS.md); dependency: milestone gate and owning contract readiness.

- Completion: Capability negotiation hides unsupported operation and reports reason. Evidence: TEST-PLATFORMS-001.

### TASK-M9-02 — Spatial

- Priority: P1; status: planned.

- Requirement: [REQ-PLATFORMS-002](../06-platforms/PLATFORMS.md); dependency: milestone gate and owning contract readiness.

- Completion: Spatial client prototype can consume versioned state without changing core. Evidence: TEST-PLATFORMS-002.

### TASK-M9-03 — Pairing

- Priority: P1; status: planned.

- Requirement: [REQ-DEVICES-001](../06-platforms/DEVICES.md); dependency: milestone gate and owning contract readiness.

- Completion: Unpaired or revoked device cannot connect. Evidence: TEST-DEVICES-001.

### TASK-M9-04 — Sync

- Priority: P1; status: planned.

- Requirement: [REQ-DEVICES-002](../06-platforms/DEVICES.md); dependency: milestone gate and owning contract readiness.

- Completion: Concurrent changes report conflict; reconnect resumes from cursor. Evidence: TEST-DEVICES-002.

### TASK-M9-05 — Delegation

- Priority: P1; status: planned.

- Requirement: [REQ-DEVICES-003](../06-platforms/DEVICES.md); dependency: milestone gate and owning contract readiness.

- Completion: Offline client cannot dispatch core-only operation and clearly reports unavailable host. Evidence: TEST-DEVICES-003.

## Epic M10 — Evolution & Spatial

Dependency: M9 accepted. Exit: all listed checks pass; security and regression checks pass.

### TASK-M10-01 — Spatial and evolution

- Priority: P1; status: planned.

- Requirement: [REQ-SPATIAL-900](../06-platforms/PLATFORMS.md); dependency: milestone gate and owning contract readiness.

- Completion: Document capability spike and demonstrate mock spatial client consuming core events. Evidence: TEST-SPATIAL-900.

### TASK-M10-02 — Offline Whisper push-to-talk

- Priority: P1; status: delivered locally 2026-12-06; device verification pending.

- Scope: Owner-approved macOS offline Whisper.cpp with pinned, verified model downloads after approval; acceptance remains tracked by the M4 Input and Session tasks above.

- Completion: Attach the recognizer and microphone helper to the existing permission-gated push-to-talk path; bundle the helper; show model readiness, test the approved download action, and surface permission/helper errors without persisting their details. Evidence: [ADR-032](../09-decisions/ADR-032.md), [EVIDENCE_M10.md](EVIDENCE_M10.md).

- Remaining: real microphone/TCC run, recognition accuracy and latency measurements. Do not mark REQ-VOICE-001 implemented until those checks pass.

### TASK-M10-03 — Responsive Control Center

- Priority: P1; status: delivered and pushed 2026-12-06; D7 visual review approved.

- Scope: Owner-requested responsive refinement of the existing Control Center. With D7 approved, REQ-DESIGN-SYSTEM-001 is implemented; the accessibility requirement remains partial.

- Completion: At compact widths, the Control Center moves its section navigation above the content without causing document-level horizontal overflow, including at 200% text scaling. Evidence: browser checks and UI tests in [EVIDENCE_M10.md](EVIDENCE_M10.md).

### TASK-M10-04 — Dashboard motion polish

- Priority: P1; status: delivered and pushed 2026-12-07.

- Scope: Owner-requested refinement of the shared Windows/macOS dashboard motion and transitions. Keep the existing reduced-motion setting and system preference behavior; avoid continuous animation when content is idle.

- Completion: Dashboard section changes and navigation have brief transitions; the idle HUD scan is now one-shot; both the app setting and OS reduced-motion preference disable CSS animation and transitions. Focused UI, browser, typecheck, and build evidence is in [M10 evidence](EVIDENCE_M10.md#shared-dashboard-motion-refinement-owner-request-2026-12-07). The full M10 gate remains blocked by its other partial requirements.
