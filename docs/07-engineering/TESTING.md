# Testing strategy

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-TESTING-001 — Quality gates

Unit, integration, contract, end-to-end, security, performance and AI evaluations. Deterministic fixtures and mocked providers by default; live paid tests opt-in. Track test IDs against requirement IDs.

**Acceptance (TEST-TESTING-001):** CI/local checks fail on broken contract or missing requirement mapping.

### REQ-TESTING-002 — Evaluation

Measure task success, tool correctness, evidence quality, latency, cost, privacy and regressions with versioned datasets. Report sample size and limitations.

**Acceptance (TEST-TESTING-002):** Candidate compared against baseline and regression threshold blocks release.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
