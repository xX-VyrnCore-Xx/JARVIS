# Learning and evaluation

**Status:** Approved design baseline; delivery: 3/3 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M7.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-LEARNING-001 — Feedback

Collect opt-in outcomes, corrections and synthetic or sanitized datasets; evaluate strategies against held-out cases and baseline. No automatic changes to privileges or security controls.

**Acceptance (TEST-LEARNING-001):** Regression prevents promotion of candidate strategy.

### REQ-LEARNING-002 — Pipeline

Version datasets, prompts, metrics and model versions; optional fine-tuning only with compatible models and sufficient hardware or authorized external compute. Separate training, validation and test sets.

**Acceptance (TEST-LEARNING-002):** Reproduce evaluation from dataset hash and configuration.

### REQ-LEARNING-003 — Governance

Review significant changes, run sandbox tests, record approvals, deploy versioned artifacts and rollback. Observe demonstrations only with explicit permission.

**Acceptance (TEST-LEARNING-003):** Unapproved candidate cannot become active.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M7 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
