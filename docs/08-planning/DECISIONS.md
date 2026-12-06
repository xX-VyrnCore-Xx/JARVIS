# Architecture decisions

**Status:** Approved design baseline; delivery: 1/1 requirements implemented ([roadmap](DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-DECISIONS-001 — Governance

Record accepted architecture baseline and alternatives in ADRs; changes affecting scope, security, architecture or cost require owner approval. Minor implementation details may be decided by coding agent with documented rationale.

**Acceptance (TEST-DECISIONS-001):** Proposed change cannot silently supersede accepted ADR.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Initial ADR register
- [ADR-001](../09-decisions/ADR-001.md)
- [ADR-002](../09-decisions/ADR-002.md)
- [ADR-003](../09-decisions/ADR-003.md)
- [ADR-004](../09-decisions/ADR-004.md)
- [ADR-005](../09-decisions/ADR-005.md)
- [ADR-006](../09-decisions/ADR-006.md)
- [ADR-007](../09-decisions/ADR-007.md)
- [ADR-008](../09-decisions/ADR-008.md)
- [ADR-009](../09-decisions/ADR-009.md)
- [ADR-010](../09-decisions/ADR-010.md)
- [ADR-011](../09-decisions/ADR-011.md)
- [ADR-012](../09-decisions/ADR-012.md)
- [ADR-013](../09-decisions/ADR-013.md)

## Later decisions
- [ADR-032 — Offline Whisper.cpp push-to-talk on macOS](../09-decisions/ADR-032.md)
