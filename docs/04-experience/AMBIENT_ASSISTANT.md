# Ambient assistant

**Status:** Approved design baseline; delivery: 0/2 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M4.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-AMBIENT-ASSISTANT-001 — Background

Native user service, tray/menu bar, optional wake word, shortcut and authorized event activation. Notification priority, grouping, quiet hours and quick actions.

**Acceptance (TEST-AMBIENT-ASSISTANT-001):** Quiet hours suppress noncritical notification; background task continues with UI closed.

### REQ-AMBIENT-ASSISTANT-002 — Screen

Swift ScreenCaptureKit and Accessibility APIs on macOS; selective capture, visible indicator, consent, sensitive-content filtering and stop control.

**Acceptance (TEST-AMBIENT-ASSISTANT-002):** Permission denial prevents capture; revoke permission stops stream.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M4 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
