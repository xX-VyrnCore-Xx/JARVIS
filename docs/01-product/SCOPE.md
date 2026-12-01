# Scope and boundaries

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-SCOPE-001 — Delivery

macOS first on M5 16 GB; Windows, iOS/iPadOS, Android later; AR/VR readiness then spatial implementation evaluation. No official Linux or web client. Linux servers and browsers remain integration targets.

**Acceptance (TEST-SCOPE-001):** Platform capability matrix excludes unsupported clients and reports unavailable actions.

### REQ-SCOPE-002 — Limits

Do not promise consciousness, universal control, unattended high-impact actions or full offline cloud equivalence. No legacy migration.

**Acceptance (TEST-SCOPE-002):** Unsupported action returns CAPABILITY_UNAVAILABLE with explanation.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
