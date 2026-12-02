# Performance and resources

**Status:** Approved design baseline; delivery: 0/2 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-PERFORMANCE-001 — Host

Initial reference M5-class MacBook Air with 16 GB unified memory, passive cooling. Detect hardware, pressure and thermal state; prioritize interactive work and dynamically reduce background activity.

**Acceptance (TEST-PERFORMANCE-001):** Stress test triggers throttling without UI freeze or uncontrolled swap.

### REQ-PERFORMANCE-002 — Budgets

Provisional targets: at most one local generation model concurrently, two active operational tasks, 4 GB OS headroom target, 30 fps avatar target with 15 fps fallback. These are engineering hypotheses, not measured guarantees.

**Acceptance (TEST-PERFORMANCE-002):** Benchmark RSS, memory pressure, TTFT, p95 latency, thermal behavior and battery drain; adjust profile before release.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
