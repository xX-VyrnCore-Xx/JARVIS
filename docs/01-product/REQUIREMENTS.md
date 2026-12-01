# Requirements governance

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-REQUIREMENTS-001 — Traceability

Domain requirements in each owning specification are normative. The generated registry maps IDs to acceptance checks, milestones and status. No requirement is implemented at baseline.

**Acceptance (TEST-REQUIREMENTS-001):** Every requirement appears exactly once in the registry and has a testable criterion.

### REQ-REQUIREMENTS-002 — Quality

Offline advanced mode preserves local functions and available local intelligence; cloud is optional for supported tasks. Security, observability and testing apply at every milestone.

**Acceptance (TEST-REQUIREMENTS-002):** Disconnect network; local authorized task works and unavailable capabilities are explicitly reported.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
