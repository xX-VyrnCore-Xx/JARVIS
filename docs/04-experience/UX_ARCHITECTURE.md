# User experience

**Status:** Approved design baseline; delivery: 0/4 requirements implemented, 3 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M3.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-UX-001 — Surfaces

Core Interface: centered holographic avatar, minimal chrome, no persistent sidebar. Separate Workspace, Control Center and Ambient Interface. Core state independent of UI.

**Acceptance (TEST-UX-001):** Close UI while task runs; reopen and recover status.

### REQ-UX-002 — Workspace

Persist projects, conversations, files, artifacts, context and tasks; activity timeline supports progress, intermediate results, pause and cancel. Render text, Markdown, code, tables, charts, media and interactive elements safely.

**Acceptance (TEST-UX-002):** Resume project after restart; untrusted HTML cannot execute.

### REQ-UX-003 — Interaction

Text, voice, images, documents, screen and authorized device events; multilingual auto-detection; contextual confirmations show target, effect, risk and expiry.

**Acceptance (TEST-UX-003):** Keyboard-only user can approve or deny action and cancel task.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M3 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

### REQ-UX-900 — Complete experience
Deliver persistent Workspace, Activity Center, Control Center and Ambient Interface, with policy management, memory dashboard, agent/model controls, notification settings and emergency stop entry point.

**Acceptance (TEST-UX-900):** End-to-end owner can configure policy, inspect memory and cancel a running task from UI.
