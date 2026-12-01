# System core

**Status:** Approved design baseline; delivery: 1/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-SYSTEM-CORE-001 — Runtime

Rust/Tokio runtime with bounded channels, cancellation tokens, supervised children and health checks. Lifecycle STARTING, READY, DEGRADED, STOPPING, STOPPED. Native launchd user service on macOS.

**Acceptance (TEST-SYSTEM-CORE-001):** Kill a worker; restart with bounded backoff; verify health and no duplicate side effects.

### REQ-SYSTEM-CORE-002 — State

Persist task and session state, checkpoints and reconciliation records. On restart identify interrupted tasks and require reconciliation before replaying effects.

**Acceptance (TEST-SYSTEM-CORE-002):** Crash after effect dispatch; recover without blindly repeating action.

### REQ-SYSTEM-CORE-003 — Resources

Bound concurrency, queues, CPU/RAM/GPU pressure and deadlines; admission control denies work above limits. Config versions and migrations support recovery.

**Acceptance (TEST-SYSTEM-CORE-003):** Saturate queue and verify RESOURCE_EXHAUSTED without process crash.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
