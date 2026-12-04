# Autonomy and governance

**Status:** Approved design baseline; delivery: 3/3 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M7.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-AUTONOMY-001 — Levels

L0 observation, L1 advisory, L2 assisted, L3 conditional, L4 goal-oriented, L5 proactive supervised. Effective autonomy is minimum of global, agent, tool and context policies.

**Acceptance (TEST-AUTONOMY-001):** L5 agent cannot override L2 tool restriction.

### REQ-AUTONOMY-002 — Risk

R0 negligible, R1 low, R2 moderate, R3 high, R4 critical; evaluate sensitivity, reversibility, impact and context. R3 requires explicit approval; R4 step-up or deny. High-impact/irreversible actions always show preview and preflight.

**Acceptance (TEST-AUTONOMY-002):** Unapproved external send or destructive action never dispatches.

### REQ-AUTONOMY-003 — Emergency

Independent emergency controller revokes capabilities, stops admission and workers, enters safe mode; audit protected with integrity verification. No agent can alter governance autonomously.

**Acceptance (TEST-AUTONOMY-003):** Kill switch works with cognitive worker hung; outstanding credentials revoked where possible.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M7 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
