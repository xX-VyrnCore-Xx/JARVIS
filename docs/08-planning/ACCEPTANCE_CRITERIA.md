# Acceptance governance

**Status:** Approved design baseline; delivery: 1/1 requirements implemented ([roadmap](DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-ACCEPTANCE-CRITERIA-001 — Evidence

Every requirement has a test ID, owner, milestone and status. Acceptance requires reproducible evidence, not merely code presence. Failed tests block milestone; deferred work requires explicit scope decision.

**Acceptance (TEST-ACCEPTANCE-CRITERIA-001):** Registry coverage check verifies unique IDs and acceptance evidence references.

## Milestone acceptance record

| Milestone | Gate result | Accepted |
|---|---|---|
| M0 | `jarvis-check milestone M0` PASS, `scripts/check.sh` and `scripts/build.sh` exit 0 (2026-12-01) | Owner directive 2026-12-01 to proceed to M1 conditional on M0 being complete; remote CI run 46616581664 on the M0 commit passed |
| M1 | `jarvis-check milestone M1` PASS; 8 slices delivered with green remote CI; 5 requirements implemented, 17 carried forward by ADR-010 (2026-12-02) | Owner directive 2026-12-02 ("push and close M1") |
| M2 | in progress: slices S1 and S2 delivered; `jarvis-check milestone M2` lists what remains | no |

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
